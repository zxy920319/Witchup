use crate::{
    Result,
    listing::Entries,
    store::{Summary, control, inventory},
};
use rusqlite::params;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io,
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use windows_sys::Win32::Storage::FileSystem::*;
use witchup_file_worker::{Request, Worker};

const BLOCK: u32 =
    FILE_ATTRIBUTE_OFFLINE | FILE_ATTRIBUTE_RECALL_ON_OPEN | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS;
pub(crate) fn private(name: &str) -> bool {
    let s = name.trim_end_matches([' ', '.']).to_ascii_lowercase();
    matches!(
        s.as_str(),
        ".codex"
            | ".dsh"
            | ".codex-internal"
            | ".codex-home"
            | ".dsh-home"
            | ".claude"
            | ".gemini"
            | ".opencode"
            | ".antigravity"
            | ".ssh"
            | ".aws"
            | ".gnupg"
            | ".git"
            | ".witchup"
            | ".witchup-vault-hold"
            | ".disksense-hold"
            | "sessions"
            | "archived_sessions"
            | "session_index.jsonl"
            | "history.jsonl"
            | "credentials.json"
            | "credentials"
            | "token"
            | "stored_tokens"
            | ".npmrc"
            | ".netrc"
            | ".kube"
            | ".azure"
            | ".docker"
            | "auth.json"
            | "witchup.db"
            | "inventory.db"
    ) || s == ".env"
        || s.starts_with(".env.")
        || [".pem", ".key", ".dpapi"].iter().any(|x| s.ends_with(x))
}
fn category(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|v| v.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "db" | "sqlite" | "sqlite3" | "vhdx" | "sys" => "protected",
        "safetensors" | "gguf" | "onnx" | "ckpt" => "model",
        "log" | "dmp" | "tmp" => "temporary",
        _ => "other",
    }
}
pub(crate) fn open(path: &Path, dir: bool) -> io::Result<File> {
    let flags = FILE_FLAG_OPEN_REPARSE_POINT | if dir { FILE_FLAG_BACKUP_SEMANTICS } else { 0 };
    let file = File::options()
        .read(true)
        .share_mode(if dir {
            FILE_SHARE_READ | FILE_SHARE_WRITE
        } else {
            FILE_SHARE_READ
        })
        .custom_flags(flags)
        .open(path)?;
    let meta = file.metadata()?;
    if meta.file_attributes() & (FILE_ATTRIBUTE_REPARSE_POINT | BLOCK) != 0 || meta.is_dir() != dir
    {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(file)
}
pub(crate) fn links(file: &File) -> io::Result<u32> {
    let mut info = FILE_STANDARD_INFO::default();
    if unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileStandardInfo,
            std::ptr::from_mut(&mut info).cast(),
            std::mem::size_of_val(&info) as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(info.NumberOfLinks)
}
pub struct Image {
    pub path: PathBuf,
    pub digest: [u8; 32],
}
#[derive(Clone)]
pub struct Grant {
    root: PathBuf,
    excludes: Vec<String>,
    live: Arc<AtomicBool>,
    hash: bool,
    _pin: Arc<File>,
}
impl Grant {
    fn scope(&self) -> Result<Vec<u8>> {
        let mut info = FILE_ID_INFO::default();
        if unsafe {
            GetFileInformationByHandleEx(
                self._pin.as_raw_handle(),
                FileIdInfo,
                std::ptr::from_mut(&mut info).cast(),
                std::mem::size_of_val(&info) as u32,
            )
        } == 0
        {
            return Err(io::Error::last_os_error().into());
        }
        let mut hash = Sha256::new();
        hash.update(b"inventory-v1");
        hash.update(info.VolumeSerialNumber.to_le_bytes());
        hash.update(info.FileId.Identifier);
        for path in &self.excludes {
            hash.update(path);
            hash.update([0])
        }
        Ok(hash.finalize().to_vec())
    }
    /// Mint only from a local user selection. Never accept paths via web IPC.
    pub fn local(root: &Path, excludes: &[PathBuf], hash: bool) -> Result<Self> {
        if !root.is_absolute()
            || root
                .components()
                .any(|c| private(&c.as_os_str().to_string_lossy()))
        {
            return Err("private or relative root".into());
        }
        let root = fs::canonicalize(root)?;
        if !root.to_string_lossy().starts_with(r"\\?\")
            || root.to_string_lossy().starts_with(r"\\?\UNC\")
            || root
                .components()
                .any(|c| private(&c.as_os_str().to_string_lossy()))
        {
            return Err("unsupported root".into());
        }
        let excludes = excludes
            .iter()
            .map(|p| fs::canonicalize(p).map(|p| p.to_string_lossy().to_lowercase()))
            .collect::<io::Result<Vec<_>>>()?;
        if excludes
            .iter()
            .any(|s| Path::new(&root.to_string_lossy().to_lowercase()).starts_with(s))
        {
            return Err("excluded root".into());
        }
        let pin = Arc::new(open(&root, true)?);
        Ok(Self {
            root,
            excludes,
            live: Arc::new(AtomicBool::new(true)),
            hash,
            _pin: pin,
        })
    }
    pub fn revoke(&self) {
        self.live.store(false, Ordering::SeqCst)
    }
    pub fn active(&self) -> bool {
        self.live.load(Ordering::SeqCst)
    }
    fn check(&self) -> io::Result<()> {
        if !self.active() {
            Err(io::ErrorKind::PermissionDenied.into())
        } else {
            Ok(())
        }
    }
}
struct Walker<'a> {
    grant: &'a Grant,
    worker: &'a mut Worker,
    db: &'a rusqlite::Transaction<'a>,
    summary: &'a mut Summary,
    progress: &'a mut dyn FnMut(&Summary),
}
impl Walker<'_> {
    fn walk(&mut self, path: &Path, depth: u16) -> Result<()> {
        self.grant.check()?;
        if depth > 128 {
            self.summary.errors += 1;
            return Ok(());
        }
        let listing = match Entries::open(path) {
            Ok(x) => x,
            Err(e) if depth == 0 => return Err(e.into()),
            Err(_) => {
                self.summary.errors += 1;
                return Ok(());
            }
        };
        for entry in listing {
            self.grant.check()?;
            let Ok((name, attr)) = entry else {
                self.summary.errors += 1;
                continue;
            };
            let Some(name) = name.to_str() else {
                self.summary.errors += 1;
                continue;
            };
            let p = path.join(name);
            if private(name)
                || self
                    .grant
                    .excludes
                    .contains(&p.to_string_lossy().to_lowercase())
            {
                self.summary.excluded += 1;
                continue;
            }
            if attr & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                self.summary.links += 1;
                continue;
            }
            if attr & BLOCK != 0 {
                self.summary.offline += 1;
                continue;
            }
            let directory = attr & FILE_ATTRIBUTE_DIRECTORY != 0;
            let Ok(file) = open(&p, directory) else {
                self.summary.errors += 1;
                continue;
            };
            if directory {
                self.walk(&p, depth + 1)?;
                drop(file);
                continue;
            }
            let Ok(nlinks) = links(&file) else {
                self.summary.errors += 1;
                continue;
            };
            let category = category(&p);
            let req = Request {
                job: self.summary.id as u64,
                sequence: self.summary.files + 1,
                hash: self.grant.hash && nlinks == 1 && category != "protected",
            };
            let result = self.worker.inspect(req, &file, || self.grant.active())?;
            self.grant.check()?;
            let relative = p
                .strip_prefix(&self.grant.root)?
                .to_str()
                .ok_or("invalid path")?;
            self.db.execute(
                "INSERT INTO entries VALUES(?,?,?,?,?,?)",
                params![
                    self.summary.id,
                    relative,
                    result.logical,
                    result.allocated,
                    category,
                    result.digest.as_ref().map(|v| v.as_slice())
                ],
            )?;
            self.summary.files += 1;
            self.summary.bytes = self
                .summary
                .bytes
                .checked_add(result.logical)
                .ok_or("size overflow")?;
            self.summary.allocated = self
                .summary
                .allocated
                .zip(result.allocated)
                .and_then(|(a, b)| a.checked_add(b));
            if self.summary.files == 1 || self.summary.files.is_multiple_of(32) {
                (self.progress)(self.summary)
            }
        }
        Ok(())
    }
}
pub fn scan(
    dir: &Path,
    image: &Image,
    grant: &Grant,
    mut progress: impl FnMut(&Summary),
) -> Result<Summary> {
    grant.check()?;
    let storage = fs::canonicalize(dir)?;
    if storage.starts_with(&grant.root)
        && !grant
            .excludes
            .contains(&storage.to_string_lossy().to_lowercase())
    {
        return Err("database within scope".into());
    }
    let scope = grant.scope()?;
    let c = control(dir)?;
    let previous = c.query_row(
        "SELECT coalesce(max(id),0) FROM scans JOIN baselines USING(id)
 WHERE status='complete' AND scope=? AND errors=0 AND offline=0 AND links=0",
        [&scope],
        |r| r.get::<_, i64>(0),
    )?;
    c.execute("INSERT INTO scans(status) VALUES('pending')", [])?;
    let id = c.last_insert_rowid();
    let result = (|| -> Result<Summary> {
        let mut worker = Worker::spawn(&image.path, image.digest, |l| {
            c.execute(
                "UPDATE scans SET pid=?,birth=?,status='running' WHERE id=?",
                params![l.pid, l.created, id],
            )
            .map_err(io::Error::other)?;
            grant.check()
        })?;
        let mut idx = inventory(dir)?;
        let tx = idx.transaction()?;
        let mut summary = Summary {
            id,
            status: "running".into(),
            started: c.query_row("SELECT started FROM scans WHERE id=?", [id], |r| r.get(0))?,
            allocated: Some(0),
            ..Default::default()
        };
        progress(&summary);
        Walker {
            grant,
            worker: &mut worker,
            db: &tx,
            summary: &mut summary,
            progress: &mut progress,
        }
        .walk(&grant.root, 0)?;
        grant.check()?;
        worker.finish()?;
        tx.execute(
            "INSERT INTO checkpoint VALUES(?,?,?)",
            params![id, summary.files, summary.bytes],
        )?;
        if previous > 0 && summary.errors == 0 && summary.offline == 0 && summary.links == 0 {
            summary.change = crate::store::difference(&tx, previous, id)?;
        }
        grant.check()?;
        tx.commit()?;
        // Keep the previous index visible until the durable control record is published.
        // Obtain the writer slot before the last grant check: a revoke may have
        // arrived while the control DB was busy. Roll back instead of publishing.
        let publication = c.unchecked_transaction()?;
        let ch = summary.change.as_ref();
        publication.execute(
            "INSERT INTO baselines VALUES(?,?,?,?,?,?)",
            params![
                id,
                scope,
                ch.map(|v| v.added),
                ch.map(|v| v.removed),
                ch.map(|v| v.resized),
                ch.map(|v| v.delta)
            ],
        )?;
        publication.execute("UPDATE scans SET status='complete',files=?,bytes=?,allocated=?,excluded=?,links=?,offline=?,errors=? WHERE id=?",params![summary.files,summary.bytes,summary.allocated,summary.excluded,summary.links,summary.offline,summary.errors,id])?;
        grant.check()?;
        publication.commit()?;
        summary.status = "complete".into();
        Ok(summary)
    })();
    if result.is_err() {
        c.execute(
            "UPDATE scans SET status=? WHERE id=?",
            params![
                if grant.active() {
                    "interrupted"
                } else {
                    "cancelled"
                },
                id
            ],
        )?;
    }
    result
}
