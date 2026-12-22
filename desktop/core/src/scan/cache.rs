//! Fixed default cache locations. Execution needs separate native confirmation.
mod action;
use super::*;
pub use action::{Receipt, apply};

#[derive(Clone, Copy, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Npm,
    Pnpm,
    Pip,
    Uv,
}

// Resolve only an unambiguous default installation. Never run a PATH shim.
fn pnpm_program(home: &Path) -> Result<PathBuf> {
    let root = home.join(r"AppData\Local\pnpm");
    let global = root.join(r"global\v11");
    let _pins = local_directory(&global)?;
    let store = fs::canonicalize(root.join(r"store\v11\links\@\pnpm\directory"))?;
    let mut found = None;
    for entry in fs::read_dir(global)?.take(65) {
        let dir = entry?.path();
        let Some(name) = dir.file_name().and_then(|v| v.to_str()) else {
            continue;
        };
        if name.len() != 64 || !name.bytes().all(|b| b.is_ascii_hexdigit()) {
            continue;
        }
        let Ok(exe) = fs::canonicalize(dir.join(r"node_modules\pnpm\pnpm.exe")) else {
            continue;
        };
        if !exe.starts_with(&store) || !exe.ends_with(r"node_modules\pnpm\pnpm.exe") {
            continue;
        }
        let path = PathBuf::from(
            exe.to_str()
                .and_then(|s| s.strip_prefix(r"\\?\"))
                .ok_or("unsupported path")?,
        );
        if found.as_ref().is_some_and(|p| p != &path) {
            return Err("multiple pnpm versions".into());
        }
        found = Some(path);
    }
    found.ok_or("pnpm not found".into())
}

impl Kind {
    pub fn location(self) -> &'static str {
        match self {
            Self::Npm => "npm-cache",
            Self::Pnpm => r"pnpm\store",
            Self::Pip => r"pip\Cache",
            Self::Uv => r"uv\cache",
        }
    }
    fn override_key(self) -> &'static str {
        match self {
            Self::Npm => "NPM_CONFIG_CACHE",
            Self::Pnpm => "npm_config_store_dir",
            Self::Pip => "PIP_CACHE_DIR",
            Self::Uv => "UV_CACHE_DIR",
        }
    }
    fn installed(self, home: &Path) -> bool {
        fn present(path: PathBuf) -> bool {
            let Some(parent) = path.parent() else {
                return false;
            };
            let Ok(_pins) = local_directory(parent) else {
                return false;
            };
            open(&path, false).is_ok()
        }
        match self {
            Self::Pnpm => pnpm_program(home).is_ok_and(present),
            Self::Npm => {
                present(r"C:\Program Files\nodejs\node.exe".into())
                    && present(r"C:\Program Files\nodejs\node_modules\npm\bin\npm-cli.js".into())
            }
            Self::Uv => present(home.join(r".local\bin\uv.exe")),
            Self::Pip => (11..=14).any(|n| {
                [
                    home.join(format!(r"AppData\Local\Programs\Python\Python3{n}")),
                    PathBuf::from(format!(r"C:\Python3{n}")),
                    PathBuf::from(format!(r"C:\Program Files\Python3{n}")),
                ]
                .iter()
                .any(|base| {
                    present(base.join("python.exe"))
                        && present(base.join(r"Lib\site-packages\pip\__main__.py"))
                })
            }),
        }
    }
}

#[derive(Default, serde::Serialize)]
pub struct Preview {
    pub files: u64,
    pub bytes: u64,
    pub skipped: u64,
    pub tool_found: bool,
    pub truncated: bool,
    pub unavailable: bool,
}

pub fn preview(kind: Kind, image: &Image, live: impl Fn() -> bool) -> Result<Preview> {
    if !live() {
        return Err("cancelled".into());
    }
    if std::env::var_os(kind.override_key()).is_some() {
        return Err("redirected".into());
    }
    let home = crate::tools::package::profile()?;
    let root = home.join(r"AppData\Local").join(kind.location());
    let Ok(grant) = Grant::local(&root, &[], false) else {
        return Ok(Preview {
            unavailable: true,
            tool_found: kind.installed(&home),
            ..Preview::default()
        });
    };
    let mut result = measure(&grant, image, &live)?;
    if !live() {
        return Err("cancelled".into());
    }
    result.tool_found = kind.installed(&home);
    Ok(result)
}

/// Directory metadata only. This estimate never replaces the two full worker
/// checks performed by apply before executing a package manager.
pub fn estimate(kind: Kind, live: impl Fn() -> bool) -> Result<Preview> {
    if !live() {
        return Err("cancelled".into());
    }
    if std::env::var_os(kind.override_key()).is_some() {
        return Err("redirected".into());
    }
    let home = crate::tools::package::profile()?;
    let root = home.join(r"AppData\Local").join(kind.location());
    let mut result = Preview {
        tool_found: kind.installed(&home),
        ..Preview::default()
    };
    let Ok(grant) = Grant::local(&root, &[], false) else {
        result.unavailable = true;
        return Ok(result);
    };
    let start = std::time::Instant::now();
    let mut stack = vec![(grant.root.clone(), 0)];
    let mut seen = 0;
    while let Some((dir, depth)) = stack.pop() {
        let Ok(_pins) = local_directory(&dir) else {
            result.skipped += 1;
            continue;
        };
        let Ok(mut items) = Entries::open(&dir) else {
            result.skipped += 1;
            continue;
        };
        while let Some(item) = items.next() {
            if seen >= 100_000 || start.elapsed().as_secs() >= 6 {
                result.truncated = true;
                return Ok(result);
            }
            seen += 1;
            if seen % 256 == 0 && !live() {
                return Err("cancelled".into());
            }
            let Ok((name, attr)) = item else {
                result.skipped += 1;
                continue;
            };
            let Some(name) = name.to_str() else {
                result.skipped += 1;
                continue;
            };
            if private(name) || attr & (BLOCK | FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
                result.skipped += 1;
                continue;
            }
            if attr & FILE_ATTRIBUTE_DIRECTORY != 0 {
                if depth < 64 {
                    stack.push((dir.join(name), depth + 1))
                } else {
                    result.skipped += 1
                }
            } else {
                result.bytes = result
                    .bytes
                    .checked_add(items.logical_size())
                    .ok_or("overflow")?;
                result.files += 1;
            }
        }
    }
    grant.check_root()?;
    Ok(result)
}
struct Meter<'a> {
    worker: Worker,
    live: &'a dyn Fn() -> bool,
    seen: usize,
    result: Preview,
}
impl Meter<'_> {
    fn walk(&mut self, path: &Path, depth: u32) -> Result<()> {
        if depth > 64 {
            self.result.skipped += 1;
            return Ok(());
        }
        for entry in Entries::open(path)? {
            if !(self.live)() {
                return Err("cancelled".into());
            }
            if self.seen == 100_000 {
                self.result.truncated = true;
                break;
            }
            self.seen += 1;
            let (name, attr) = entry?;
            let Some(name) = name.to_str() else {
                self.result.skipped += 1;
                continue;
            };
            if private(name) || attr & (BLOCK | FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
                self.result.skipped += 1;
                continue;
            }
            let child = path.join(name);
            let dir = attr & FILE_ATTRIBUTE_DIRECTORY != 0;
            let Ok(file) = open(&child, dir) else {
                self.result.skipped += 1;
                continue;
            };
            if dir {
                self.walk(&child, depth + 1)?;
                drop(file);
                if self.result.truncated {
                    break;
                }
            } else if links(&file)? == 1 {
                let request = Request {
                    job: 1,
                    sequence: self.result.files + 1,
                    hash: false,
                };
                let meta = self.worker.inspect(request, &file, self.live)?;
                self.result.bytes = self
                    .result
                    .bytes
                    .checked_add(meta.logical)
                    .ok_or("overflow")?;
                self.result.files += 1;
            } else {
                self.result.skipped += 1;
            }
        }
        Ok(())
    }
}

/// Isolated smoke fixtures may also supply an already authorized folder.
pub fn measure(grant: &Grant, image: &Image, live: &dyn Fn() -> bool) -> Result<Preview> {
    grant.check_root()?;
    if !grant.excludes.is_empty() || grant.hash || grant.root.parent().is_none() || !live() {
        return Err("unsupported scope".into());
    }
    let active = || grant.active() && live();
    let worker = Worker::spawn(&image.path, image.digest, |_| grant.check())?;
    let mut meter = Meter {
        worker,
        live: &active,
        seen: 0,
        result: Preview::default(),
    };
    meter.walk(&grant.root, 0)?;
    grant.check_root()?;
    if !active() {
        return Err("cancelled".into());
    }
    Ok(meter.result)
}
