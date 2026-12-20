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
            }
            if depth > 0
                && root.ends_with("__pycache__")
                && name.ends_with(".pyc")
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
