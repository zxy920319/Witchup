//! Local metadata only. Never invoke Git, read a session index or authorize removal.
use super::*;
use crate::listing::Entries;
use serde::Serialize;

#[derive(Default, Serialize)]
pub struct Estimate {
    pub kind: &'static str,
    pub total: u64,
    pub dependencies: u64,
    pub bytecode: u64,
    pub candidates: u64,
    pub samples: Vec<(String, u64)>,
    pub skipped: u64,
    pub busy: u64,
    pub pnpm: bool,
    pub uv: bool,
    pub modules_bytes: u64,
    pub venv_bytes: u64,
    pub pnpm_found: bool,
    pub uv_found: bool,
}
impl Estimate {
    /// Explicit second scope, metadata only. Never resolve PATH or execute a shim.
    pub fn check_default_tools(&mut self) -> Result<()> {
        self.check_tools(&crate::tools::package::profile()?);
        Ok(())
    }
    fn check_tools(&mut self, profile: &Path) {
        let found = |relative: &str| {
            let path = profile.join(relative);
            let Ok(_pins) = crate::scan::local_directory(path.parent().unwrap()) else {
                return false;
            };
            open(&path, false).is_ok_and(|f| f.metadata().is_ok_and(|m| m.is_file() && m.len() > 0))
        };
        self.uv_found = found(r".local\bin\uv.exe");
        self.pnpm_found = [
            r"AppData\Local\pnpm\bin\pnpm.cmd",
            r"AppData\Local\pnpm\pnpm.exe",
            r"AppData\Roaming\npm\pnpm.cmd",
        ]
        .iter()
        .any(|p| found(p));
    }
}
fn marker(path: &Path) -> Result<Option<bool>> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0 => Ok(Some(m.is_dir())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        _ => Err("invalid marker".into()),
    }
}
struct Walk<'a> {
    selected: &'a Path,
    skipped_roots: &'a [PathBuf],
    left: usize,
    out: Estimate,
}
impl Walk<'_> {
    fn walk(
        &mut self,
        root: &Path,
        depth: u8,
        cached: bool,
        live: &impl Fn() -> bool,
    ) -> Result<()> {
        if depth > 64 || !live() {
            return Err("interrupted".into());
        }
        let _dir = open(root, true)?;
        if depth > 0 && !matches!(marker(&root.join(".git")), Ok(None)) {
            self.out.skipped += 1;
            return Ok(());
        }
        let add = |total: &mut u64, n| -> Result<()> {
            *total = total.checked_add(n).ok_or("size overflow")?;
            Ok(())
        };
        for entry in Entries::open(root)? {
            self.left = self.left.checked_sub(1).ok_or("entry limit")?;
            if self.left.is_multiple_of(128) && !live() {
                return Err("cancelled".into());
            }
            let (name, attr) = entry?;
            let Some(name) = name.to_str() else {
                self.out.skipped += 1;
                continue;
            };
            if name.eq_ignore_ascii_case(".git") {
                continue;
            }
            let path = root.join(name);
            if private(name)
                || attr
                    & (FILE_ATTRIBUTE_REPARSE_POINT
                        | FILE_ATTRIBUTE_OFFLINE
                        | FILE_ATTRIBUTE_RECALL_ON_OPEN
                        | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS
                        | FILE_ATTRIBUTE_ENCRYPTED
                        | FILE_ATTRIBUTE_SYSTEM)
                    != 0
                || self
                    .skipped_roots
                    .iter()
                    .any(|e| Path::new(&path.to_string_lossy().to_lowercase()).starts_with(e))
            {
                self.out.skipped += 1;
                continue;
            }
            if attr & FILE_ATTRIBUTE_DIRECTORY != 0 {
                let cache = matches!(
                    name,
                    "node_modules" | ".venv" | ".next" | "__pycache__" | ".pytest_cache" | ".cache"
                );
                self.walk(&path, depth + 1, cached || cache, live)?;
                continue;
            }
            let file = match dependencies::exclusive(&path) {
                Ok(f) => f,
                Err(e) => {
                    if matches!(e.raw_os_error(), Some(32 | 33)) {
                        self.out.busy += 1;
                    }
                    self.out.skipped += 1;
                    continue;
                }
            };
            if links(&file)? != 1 {
                self.out.skipped += 1;
                continue;
            }
            let m = file.metadata()?;
            add(&mut self.out.total, m.len())?;
            if cached {
                add(&mut self.out.dependencies, m.len())?;
                let relative = path.strip_prefix(self.selected)?;
                if relative.starts_with("node_modules") {
                    add(&mut self.out.modules_bytes, m.len())?;
                }
                if relative.starts_with(".venv") {
                    add(&mut self.out.venv_bytes, m.len())?;
                }
            }
            if depth > 0
                && root.ends_with("__pycache__")
                && path
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("pyc"))
                && m.modified()?
                    .elapsed()
                    .is_ok_and(|age| age.as_secs() >= 7 * 86400)
                && let Some(parent) = root.parent()
                && let Some((stem, _)) = name.split_once('.')
                && !stem.is_empty()
                && !private(&format!("{stem}.py"))
                && let Ok(source) = open(&parent.join(format!("{stem}.py")), false)
                && links(&source)? == 1
            {
                self.out.candidates += 1;
                add(&mut self.out.bytecode, m.len())?;
                if self.out.samples.len() < 50
                    && let Some(relative) = path.strip_prefix(self.selected)?.to_str()
                    && relative.len() <= 512
                    && !relative.chars().any(|c| {
                        c.is_control()
                            || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
                    })
                {
                    self.out.samples.push((relative.to_owned(), m.len()));
                }
            }
        }
        Ok(())
    }
}
impl Selection {
    pub fn estimate(&self, dir: &Path, live: impl Fn() -> bool) -> Result<Estimate> {
        if self.root.parent().and_then(Path::parent).is_none() {
            return Err("scope too broad".into());
        }
        let mut excluded = crate::cleanup::exclusions(dir)?;
        excluded.push(PathBuf::from(
            dir.canonicalize()?.to_string_lossy().to_lowercase(),
        ));
        let folded = PathBuf::from(self.root.to_string_lossy().to_lowercase());
        if excluded.iter().any(|e| folded.starts_with(e)) {
            return Err("excluded".into());
        }
        let kind = match marker(&self.root.join(".git"))? {
            Some(true) => "main",
            Some(false) => "linked",
            None => return Err("select checkout root".into()),
        };
        let has = |file: &str| open(&self.root.join(file), false).is_ok();
        let mut walker = Walk {
            selected: &self.root,
            skipped_roots: &excluded,
            left: 100_000,
            out: Estimate {
                kind,
                pnpm: has("package.json") && has("pnpm-lock.yaml"),
                uv: has("pyproject.toml") && has("uv.lock"),
                ..Default::default()
            },
        };
        walker.walk(&self.root, 0, false, &live)?;
        if !live() {
            return Err("cancelled".into());
        }
        Ok(walker.out)
    }
}
#[test]
fn explicit_default_tools_and_missing_tools() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let profile = temp.path();
    let mut estimate = Estimate::default();
    for (rel, want) in [
        (r".local\bin\uv.exe", (true, false)),
        (r"AppData\Local\pnpm\bin\pnpm.cmd", (false, true)),
    ] {
        let path = profile.join(rel);
        fs::create_dir_all(path.parent().unwrap())?;
        fs::write(&path, b"not executable")?;
        estimate.check_tools(profile);
        assert_eq!((estimate.uv_found, estimate.pnpm_found), want);
        fs::remove_file(path)?;
        estimate.check_tools(profile);
        assert!(!estimate.uv_found && !estimate.pnpm_found);
    }
    Ok(())
}
