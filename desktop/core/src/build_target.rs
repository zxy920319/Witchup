use super::*;
use sha2::{Digest, Sha256};
use std::os::windows::fs::MetadataExt;

#[derive(Clone, serde::Serialize)]
pub struct BuildTarget {
    pub path: String,
    pub bytes: u64,
    pub partial: bool,
    pub selectable: bool,
    #[serde(skip)]
    seal: [u8; 32],
}
struct Walk<'a> {
    excluded: Vec<PathBuf>,
    live: &'a dyn Fn() -> bool,
    hash: Sha256,
    bytes: u64,
    partial: bool,
    handles: Option<Vec<(File, bool)>>,
}
impl<'a> Walk<'a> {
    fn new(state: &Path, live: &'a dyn Fn() -> bool, execute: bool) -> Result<Self> {
        let excluded = cleanup::exclusions(state)?
            .into_iter()
            .chain([state.canonicalize()?])
            .map(|p| PathBuf::from(p.to_string_lossy().to_lowercase()))
            .collect();
        Ok(Self {
            excluded,
            live,
            hash: Sha256::new(),
            bytes: 0,
            partial: false,
            handles: execute.then(Vec::new),
        })
    }
    fn visit(&mut self, path: &Path, m: fs::Metadata, depth: u32) -> Result<()> {
        if depth > 96
            || m.file_attributes() & 0x400 != 0
            || private(path.file_name().ok_or("name")?.to_str().ok_or("encoding")?)
        {
            return Err("excluded".into());
        }
        let name = path.to_str().ok_or("encoding")?;
        self.hash.update((name.len() as u64).to_le_bytes());
        self.hash.update(name.as_bytes());
        self.hash.update(m.file_attributes().to_le_bytes());
        self.hash.update(m.last_write_time().to_le_bytes());
        self.hash.update(m.creation_time().to_le_bytes());
        if !m.is_dir() {
            self.hash.update(m.len().to_le_bytes());
        }
        if m.is_dir() {
            if !(self.live)()
                || self
                    .excluded
                    .iter()
                    .any(|e| Path::new(&name.to_lowercase()).starts_with(e))
            {
                return Err("excluded".into());
            }
            let _pin = open(path, true).map_err(|e| format!("dir {path:?} {e}"))?;
            for item in fs::read_dir(path)? {
                let child = item?;
                if let Err(e) = self.visit(&child.path(), child.metadata()?, depth + 1) {
                    if self.handles.is_some() || !(self.live)() {
                        return Err(e);
                    }
                    self.partial = true;
                }
            }
        } else {
            self.bytes = self.bytes.saturating_add(m.len());
        }
        if let Some(handles) = &mut self.handles {
            // Only hard-linked outputs may need concurrent handles to the same file.
            let shared = !m.is_dir()
                && match open(path, false) {
                    Ok(f) => links(&f)? > 1,
                    Err(e) if e.raw_os_error() == Some(32) => true,
                    Err(e) => return Err(e.into()),
                };
            let f = File::options()
                .access_mode(FILE_GENERIC_READ | DELETE)
                .share_mode(if shared {
                    windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ
                        | windows_sys::Win32::Storage::FileSystem::FILE_SHARE_DELETE
                } else {
                    0
                })
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
                .open(path)
                .map_err(|e| format!("pin {path:?} {e}"))?;
            let now = f.metadata()?;
            if now.file_attributes() != m.file_attributes()
                || now.file_attributes() & (UNSAFE | FILE_ATTRIBUTE_READONLY) != 0
                || now.creation_time() != m.creation_time()
                || now.last_write_time() != m.last_write_time()
                || (!m.is_dir() && now.len() != m.len())
            {
                return Err("changed".into());
            }
            let multiple = shared && links(&f)? > 1;
            if shared && !multiple {
                return Err("busy".into());
            }
            handles.push((f, multiple));
        }
        Ok(())
    }
}
impl BuildTarget {
    pub fn preview(project: &Path, state: &Path, live: &dyn Fn() -> bool) -> Result<Vec<Self>> {
        let target = project.join("target");
        let _pins = local_directory(&target)?;
        let target = target.canonicalize()?;
        if cleanup::blocked(&target) {
            return Err("protected".into());
        }
        let mut rows = vec![];
        let mut files = 0u64;
        let mut walk = Walk::new(state, live, false)?;
        let folded = PathBuf::from(target.to_string_lossy().to_lowercase());
        if walk.excluded.iter().any(|e| folded.starts_with(e)) {
            return Err("protected".into());
        }
        for item in fs::read_dir(&target)? {
            let item = item?;
            let path = item.path();
            let m = item.metadata()?;
            if !m.is_dir() {
                if m.file_attributes() & 0x400 == 0 && !private(&item.file_name().to_string_lossy())
                {
                    files = files.saturating_add(m.len())
                }
                continue;
            }
            walk.hash = Sha256::new();
            walk.bytes = 0;
            walk.partial = false;
            let failed = walk.visit(&path, fs::symlink_metadata(&path)?, 0).is_err();
            if !live() {
                return Err("cancelled".into());
            }
            let partial = failed || walk.partial;
            let name = item.file_name();
            let name = name.to_str().unwrap_or("");
            let known = matches!(name, "debug" | "release" | "go-build")
                || (!partial
                    && (path.join(".rustc_info.json").is_file()
                        || path.join("CACHEDIR.TAG").is_file()));
            rows.push(Self {
                path: path.to_str().ok_or("encoding")?.into(),
                bytes: walk.bytes,
                partial,
                selectable: known
                    && !partial
                    && !walk.excluded.iter().any(|e| {
                        e.starts_with(PathBuf::from(path.to_string_lossy().to_lowercase()))
                    }),
                seal: walk.hash.clone().finalize().into(),
            });
        }
        if files > 0 {
            rows.push(Self {
                path: format!("{} · 顶层文件", target.display()),
                bytes: files,
                partial: false,
                selectable: false,
                seal: [0; 32],
            })
        }
        Ok(rows)
    }
    pub fn remove(&self, state: &Path, live: &dyn Fn() -> bool) -> Result<()> {
        if !self.selectable || !live() {
            return Err("invalid".into());
        }
        cleanup::audited(state, "target".into(), "build_delete", || {
            let path = Path::new(&self.path);
            let _pins = local_directory(path.parent().ok_or("parent")?)?;
            let _ledger = Ledger::open(state)?;
            Ledger::require_available(state, &local_directory(path)?, false)?;
            let mut walk = Walk::new(state, live, true)?;
            if walk
                .excluded
                .iter()
                .any(|e| e.starts_with(PathBuf::from(self.path.to_lowercase())))
            {
                return Err("protected".into());
            }
            walk.visit(path, fs::symlink_metadata(path)?, 0)?;
            if <[u8; 32]>::from(walk.hash.finalize()) != self.seal || !live() {
                return Err("changed".into());
            }
            for (handle, shared) in walk.handles.ok_or("invalid")? {
                if shared {
                    use windows_sys::Win32::Storage::FileSystem::{
                        FILE_DISPOSITION_FLAG_DELETE, FILE_DISPOSITION_FLAG_POSIX_SEMANTICS,
                        FILE_DISPOSITION_INFO_EX, FileDispositionInfoEx,
                    };
                    let info = FILE_DISPOSITION_INFO_EX {
                        Flags: FILE_DISPOSITION_FLAG_DELETE | FILE_DISPOSITION_FLAG_POSIX_SEMANTICS,
                    };
                    if unsafe {
                        SetFileInformationByHandle(
                            handle.as_raw_handle(),
                            FileDispositionInfoEx,
                            std::ptr::from_ref(&info).cast(),
                            std::mem::size_of_val(&info) as u32,
                        )
                    } == 0
                    {
                        return Err(io::Error::last_os_error().into());
                    }
                } else {
                    delete_pinned(handle).map_err(|e| format!("delete {e}"))?;
                }
            }
            if !absent(path) {
                return Err("verify".into());
            }
            Ok(())
        })
    }
}
#[test]
fn target_fixture() -> Result<()> {
    let state = tempfile::tempdir()?;
    let tmp = tempfile::tempdir()?;
    let debug = tmp.path().join("target/debug");
    fs::create_dir_all(&debug)?;
    for i in 0..140 {
        fs::write(debug.join(i.to_string()), b"abc")?;
    }
    File::create(debug.join("big.rlib"))?.set_len(90_000_000)?;
    let preview = || BuildTarget::preview(tmp.path(), state.path(), &|| true);
    let row = preview()?.remove(0);
    assert_eq!(row.bytes, 90_000_420);
    fs::write(debug.join("new"), b"xyz")?;
    assert!(row.remove(state.path(), &|| true).is_err());
    assert!(debug.join("new").exists());
    fs::create_dir(debug.join("deps"))?;
    fs::hard_link(debug.join("new"), debug.join("deps/new"))?;
    fs::hard_link(debug.join("new"), tmp.path().join("outside"))?;
    preview()?[0].remove(state.path(), &|| true)?;
    assert_eq!(fs::read(tmp.path().join("outside"))?, b"xyz");
    assert!(!debug.exists());
    Ok(())
}
#[test]
#[ignore]
fn profile_local_target() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = crate::names::env_var("WUMODE_BENCH_PROJECT", "WITCHUP_BENCH_PROJECT")?;
    let now = std::time::Instant::now();
    let rows = BuildTarget::preview(Path::new(&root), dir.path(), &|| true)?;
    eprintln!(
        "{} dirs, {} bytes, {:?}",
        rows.len(),
        rows.iter().map(|r| r.bytes).sum::<u64>(),
        now.elapsed()
    );
    for r in rows.iter().filter(|r| r.bytes > 500000000) {
        eprintln!(
            "{} {} partial={} select={}",
            r.path, r.bytes, r.partial, r.selectable
        )
    }
    Ok(())
}
