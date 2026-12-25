//! Explicitly selected, recoverable build and agent output. No recursive deletion.
use super::*;

#[derive(Serialize, Clone)]
pub struct Output {
    pub path: String,
    pub root: String,
    pub kind: &'static str,
    pub bytes: u64,
    pub created_seconds: Option<u64>,
    pub idle_seconds: Option<u64>,
    #[serde(skip)]
    name: String,
    #[serde(skip)]
    scope: Vec<u8>,
    #[serde(skip)]
    stamp: [u8; 32],
}
fn agent_name(name: &str) -> bool {
    let v: Vec<_> = name.split('\\').collect();
    v.len() == 3
        && AGENT_NAMES.contains(&v[0])
        && matches!(v[1], "tmp" | "temp" | "logs" | "log" | "cache")
        && !private(v[2])
        && !v[2].contains(['/', ':'])
        && !v[2].chars().any(char::is_control)
        && (v[2].ends_with(".tmp") || v[2].ends_with(".log"))
}
pub(super) fn recovery_path(g: &Grant, name: &str) -> Result<PathBuf> {
    if agent_name(name) && g.root == fs::canonicalize(crate::tools::package::profile()?)? {
        let p = g.root.join(name);
        if !g
            .excludes
            .iter()
            .any(|e| Path::new(&p.to_string_lossy().to_lowercase()).starts_with(e))
        {
            return Ok(p);
        }
        return Err("excluded".into());
    }
    relative_path(g, name)
}
fn build_name(name: &str) -> bool {
    let Some((base, _)) = name.split_once('\\') else {
        return false;
    };
    matches!(
        base,
        "target"
            | "dist"
            | "build"
            | ".next"
            | ".nuxt"
            | "__pycache__"
            | ".pytest_cache"
            | ".turbo"
            | ".vite"
    ) && !name.split('\\').any(|p| {
        matches!(
            p,
            "." | ".." | ".git" | "node_modules" | ".wumode-vault-hold" | ".witchup-vault-hold"
        )
    }) && matches!(
        Path::new(name).extension().and_then(|v| v.to_str()),
        Some(
            "o" | "obj"
                | "rlib"
                | "rmeta"
                | "pdb"
                | "pyc"
                | "tsbuildinfo"
                | "map"
                | "tmp"
                | "log"
                | "d"
                | "ilk"
                | "wasm"
                | "class"
                | "cache"
        )
    )
}
fn protected(p: &Path, rs: &[Rule]) -> bool {
    let lower = PathBuf::from(p.to_string_lossy().to_lowercase());
    rs.iter()
        .any(|r| r.kind != "allow" && lower.starts_with(&r.path))
}
pub fn collect(
    dir: &Path,
    projects: &[PathBuf],
    agents: bool,
    custom: bool,
    live: &dyn Fn() -> bool,
) -> Result<(Vec<Output>, bool)> {
    let rs = rules(&database(dir)?)?;
    let mut out = vec![];
    let mut partial = false;
    let mut budget = 30000usize;
    let mut seen = std::collections::HashSet::new();
    let mut roots = vec![];
    if agents {
        roots.push((crate::tools::package::profile()?, true, false))
    }
    if custom {
        roots.extend(
            rs.iter()
                .filter(|r| r.kind == "allow")
                .map(|r| (PathBuf::from(&r.path), false, true)),
        )
    }
    roots.extend(projects.iter().map(|p| (p.clone(), false, false)));
    let start = std::time::Instant::now();
    for (root, ai, user) in roots {
        let Ok(g) = Grant::local(&root, &[dir.to_owned()], true) else {
            partial = true;
            continue;
        };
        if protected(&g.root, &rs) || blocked(&g.root) {
            continue;
        }
        let mut stack = vec![];
        if user {
            stack.push(String::new())
        } else if ai {
            for tool in AGENT_NAMES {
                for leaf in ["tmp", "temp", "logs", "log", "cache"] {
                    stack.push(format!("{tool}\\{leaf}"))
                }
            }
        } else {
            for leaf in [
                "target",
                "dist",
                "build",
                ".next",
                ".nuxt",
                "__pycache__",
                ".pytest_cache",
                ".turbo",
                ".vite",
            ] {
                stack.push(leaf.to_owned())
            }
        }
        let scope = g.scope()?;
        let mut per_root = 0;
        while let Some(sub) = stack.pop() {
            if !live() {
                return Err("cancelled".into());
            }
            let base = g.root.join(&sub);
            if protected(&base, &rs) || (!ai && blocked(&base)) {
                continue;
            }
            let Ok(_pins) = local_directory(&base) else {
                continue;
            };
            if base.join(".git").try_exists().unwrap_or(true) {
                continue;
            }
            let Ok(entries) = fs::read_dir(&base) else {
                partial = true;
                continue;
            };
            for e in entries.flatten() {
                if per_root >= 120 {
                    partial = true;
                    stack.clear();
                    break;
                }
                if budget == 0 || out.len() >= 400 || start.elapsed().as_secs() >= 12 {
                    return Ok((out, true));
                }
                budget -= 1;
                let Ok(file) = e.file_name().into_string() else {
                    continue;
                };
                if private(&file)
                    || file.starts_with(".wumode")
                    || file.starts_with(".witchup")
                    || file == ".git"
                    || file == "node_modules"
                {
                    continue;
                }
                let name = if user { file } else { format!("{sub}\\{file}") };
                let Ok(ft) = e.file_type() else { continue };
                if ft.is_dir() && !ai && !user && name.matches('\\').count() < 8 {
                    stack.push(name);
                    continue;
                }
                if !ft.is_file()
                    || !(if user {
                        true
                    } else if ai {
                        agent_name(&name)
                    } else {
                        build_name(&name)
                    })
                {
                    continue;
                }
                let Ok(p) = recovery_path(&g, &name) else {
                    continue;
                };
                if protected(&p, &rs) || !seen.insert(p.to_string_lossy().to_lowercase()) {
                    continue;
                }
                let Ok(f) = open(&p, false) else {
                    partial = true;
                    continue;
                };
                if user && eligible(dir, &p, &rs, &f).is_none() {
                    continue;
                }
                let m = f.metadata()?;
                if links(&f)? != 1 || m.len() == 0 || m.len() > 64 * 1024 * 1024 {
                    continue;
                }
                let age = |v: io::Result<std::time::SystemTime>| {
                    v.ok()?.elapsed().ok().map(|t| t.as_secs())
                };
                per_root += 1;
                out.push(Output {
                    path: p.display().to_string(),
                    root: g.root.display().to_string(),
                    kind: if ai {
                        "ai"
                    } else if user {
                        "custom"
                    } else {
                        "artifacts"
                    },
                    bytes: m.len(),
                    created_seconds: age(m.created()),
                    idle_seconds: age(m.modified())
                        .zip(age(m.accessed()))
                        .map(|(a, b)| a.min(b)),
                    scope: scope.clone(),
                    stamp: location_stamp(&f, &name)?,
                    name,
                });
            }
        }
    }
    Ok((out, partial))
}
impl Output {
    pub fn hold(&self, dir: &Path, image: &Image, live: &dyn Fn() -> bool) -> Result<i64> {
        let g = Grant::local(Path::new(&self.root), &[dir.to_owned()], true)?;
        if g.scope()? != self.scope || !live() {
            return Err("changed".into());
        }
        let path = recovery_path(&g, &self.name)?;
        let parent = path.parent().ok_or("parent")?;
        let pins = local_directory(parent)?;
        crate::coordinator::Ledger::require_idle(dir, &pins)?;
        let c = database(dir)?;
        let f = File::options()
            .access_mode(FILE_GENERIC_READ | DELETE)
            .share_mode(0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(&path)?;
        if f.metadata()?.file_attributes() & (FILE_ATTRIBUTE_REPARSE_POINT | BLOCK) != 0
            || links(&f)? != 1
            || location_stamp(&f, &self.name)? != self.stamp
            || protected(&path, &rules(&c)?)
        {
            return Err("changed".into());
        }
        if self.kind == "custom" && eligible(dir, &path, &rules(&c)?, &f).is_none() {
            return Err("revoked".into());
        }
        let mut worker = Worker::spawn(&image.path, image.digest, |_| Ok(()))?;
        let info = worker.inspect(
            Request {
                job: 1,
                sequence: 1,
                hash: true,
            },
            &f,
            live,
        )?;
        let row = Candidate {
            entry: 0,
            relative: self.name.clone(),
            bytes: self.bytes,
            allocated: None,
            kind: "review",
            created_seconds: self.created_seconds,
            idle_seconds: self.idle_seconds,
            stamp: self.stamp,
            digest: info.digest.ok_or("digest")?,
        };
        if !live() || protected(&path, &rules(&c)?) {
            return Err("changed".into());
        }
        tracked(dir, self.kind.to_owned(), "hold", |op| {
            isolate(&g, &c, parent, &f, &row, op)
        })
    }
}
#[test]
fn narrow_outputs() {
    assert!(agent_name(r".codex\logs\run.log"));
    assert!(!agent_name(r".codex\sessions\run.log"));
    assert!(!agent_name(r".codex\logs\.env.log"));
    assert!(build_name(r"target\debug\deps\a.rlib"));
    assert!(!build_name(r"src\a.obj"));
    assert!(!build_name(r"dist\source.ts"));
}

#[test]
fn build_hold_roundtrip() -> Result<()> {
    let scope = tempfile::tempdir()?;
    let dir = scope.path().join("state");
    let root = scope.path().join("sample");
    fs::create_dir(&dir)?;
    fs::create_dir_all(root.join("target/debug"))?;
    let file = root.join("target/debug/app.pdb");
    fs::write(&file, b"test")?;
    fs::write(root.join("target/debug/source.ts"), b"keep")?;
    let worker = super::recovery_tests::worker()?;
    let inspect = || collect(&dir, std::slice::from_ref(&root), false, false, &|| true);
    let (rows, _) = inspect()?;
    assert_eq!(rows.len(), 1);
    fs::write(&file, b"changed")?;
    assert!(rows[0].hold(&dir, &worker, &|| true).is_err());
    let (rows, _) = inspect()?;
    let id = rows[0].hold(&dir, &worker, &|| true)?;
    assert!(present(&dir, &root, id)?);
    assert!(!file.exists());
    restore(&dir, &root, id, &worker)?;
    assert_eq!(fs::read(&file)?, b"changed");
    add(&dir, &root, "protect")?;
    assert!(inspect()?.0.is_empty());
    assert!(rows[0].hold(&dir, &worker, &|| true).is_err());
    Ok(())
}

// Only previously isolated items from this workflow can use this disposal route.
// It never qualifies for the low-risk, immediate-delete operation.
pub(super) fn held_output(
    c: &Connection,
    id: i64,
    name: &str,
    path: &Path,
    rs: &[Rule],
) -> Result<bool> {
    let source:Option<String>=c.query_row("SELECT a.object FROM cleanup_links l JOIN cleanup_audit a ON a.id=l.operation WHERE l.hold=? AND a.action='hold'",[id],|r|r.get(0)).optional()?;
    Ok(!protected(path, rs)
        && match source.as_deref() {
            Some("ai") => agent_name(name),
            Some("artifacts") => build_name(name) && !blocked(path),
            _ => false,
        })
}
