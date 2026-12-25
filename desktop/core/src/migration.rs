//! Read-only legacy snapshots and a separate, inactive staging database.
//! Never point old writers at the staging database or enable legacy grants.
use crate::Result;
use rusqlite::{
    Connection, OpenFlags, OptionalExtension,
    backup::{Backup, StepResult},
    params,
};
use sha2::{Digest, Sha256};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::{collections::BTreeMap, fs::File, io::Read, os::windows::io::AsRawHandle, path::Path};
use std::{path::PathBuf, sync::Arc};
use windows_sys::Win32::Storage::FileSystem::*;
type PhysicalId = (u64, [u8; 16]);
pub mod preflight;
mod preimage;
mod reconcile;
pub use reconcile::{Review, review_backups};
struct Frozen {
    origin: [u8; 16],
    db: Connection,
    _pin: File,
    aliases: std::collections::BTreeSet<std::path::PathBuf>,
}

#[derive(Clone, Copy)]
pub enum Kind {
    Timeline,
    Actions,
    Public,
    Internal,
    Activity,
    Settings,
    KnownRuntime,
    Scopes,
    Bench,
    Trees,
    Jobs,
    Installation,
    Provider,
    Manifest,
    Development,
    Home,
    Review,
    PublicReviews,
    InternalReviews,
}
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Binding {
    project_id: String,
    observer_device: String,
}
#[derive(serde::Deserialize)]
struct Provider {
    provider: String,
    model: Option<String>,
    base: Option<String>,
}
#[derive(serde::Deserialize)]
struct Development {
    repo: String,
    request: String,
    execution: String,
    base: String,
}
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Home {
    enabled: bool,
    project_id: String,
    cpu_sensor: String,
}
fn uuid(s: &str) -> bool {
    s.len() == 36
        && s != "00000000-0000-0000-0000-000000000000"
        && s.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
}
fn opaque(s: &str) -> String {
    format!("{:x}", Sha256::digest(s.as_bytes()))
}
/// Historical references only. No address, login blob, executable, live
/// permission, prompt or external adapter is copied to the archive.
fn reference(
    kind: Kind,
    data: &[u8],
    excluded: &[PathBuf],
) -> Result<(&'static str, serde_json::Value, bool)> {
    use serde_json::json;
    Ok(match kind {
        Kind::Installation => {
            let v: Binding = serde_json::from_slice(data)?;
            if !uuid(&v.project_id) || !uuid(&v.observer_device) {
                return Err("invalid installation".into());
            }
            (
                "D13",
                json!({"project":opaque(&v.project_id),"device":opaque(&v.observer_device),"enabled":false}),
                true,
            )
        }
        Kind::Provider => {
            let v: Provider = serde_json::from_slice(data)?;
            if !matches!(v.provider.as_str(), "openai" | "ollama" | "codex")
                || v.model.as_ref().is_some_and(|s| {
                    s.is_empty() || s.len() > 160 || s.chars().any(char::is_control)
                })
                || (v.provider != "codex"
                    && (v.model.is_none() || v.base.as_deref().is_none_or(str::is_empty)))
            {
                return Err("unreviewed model".into());
            }
            (
                "D16",
                json!({"purpose":"review","provider":v.provider,"model":v.model,"source":v.base.as_deref().map(opaque),"enabled":false}),
                true,
            )
        }
        Kind::Manifest => {
            let files: BTreeMap<String, String> = serde_json::from_slice(data)?;
            if !files.contains_key("orcad/.version")
                || !files
                    .values()
                    .all(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()))
            {
                return Err("unknown legacy manifest".into());
            }
            (
                "D17",
                json!({"version_digest":files["orcad/.version"],"manifest_digest":format!("{:x}",Sha256::digest(data)),"entries":files.len(),"enabled":false}),
                false,
            )
        }
        Kind::Development => {
            let v: Development = serde_json::from_slice(data)?;
            if !scoped_path(&v.repo, excluded)
                || !uuid(&v.request)
                || !uuid(&v.execution)
                || v.base.len() != 40
                || !v.base.bytes().all(|b| b.is_ascii_hexdigit())
            {
                return Err("unbound repository".into());
            }
            (
                "D19",
                json!({"repository":v.repo,"request":v.request,"execution":v.execution,"base":v.base,"enabled":false}),
                true,
            )
        }
        Kind::Home => {
            let v: Home = serde_json::from_slice(data)?;
            if !uuid(&v.project_id)
                || !v.cpu_sensor.strip_prefix("sensor.").is_some_and(|s| {
                    !s.is_empty()
                        && s.len() < 256
                        && s.bytes()
                            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
                })
            {
                return Err("invalid home reference".into());
            }
            (
                "D21",
                json!({"previous":v.enabled,"project":opaque(&v.project_id),"sensor":opaque(&v.cpu_sensor),"enabled":false}),
                true,
            )
        }
        _ => return Err("unsupported reference".into()),
    })
}
#[derive(serde::Deserialize)]
struct LegacyJob {
    id: String,
    mode: String,
    state: String,
}
#[derive(serde::Deserialize)]
struct Trees {
    time: u64,
    // Neither descriptions nor the previous assessment confer authority.
    rows: BTreeMap<
        String,
        (
            serde::de::IgnoredAny,
            u64,
            u64,
            serde::de::IgnoredAny,
            serde::de::IgnoredAny,
        ),
    >,
}
fn historical_pref(key: &str, raw: &str) -> Result<(&'static str, Vec<u8>)> {
    let v: serde_json::Value = serde_json::from_str(raw)?;
    let domain = match key {
        "auto_sessions" | "armed" if v.is_boolean() => "D07",
        "daily" | "expiry" | "startup" if v.is_boolean() => "D09",
        "hour" if v.as_u64().is_some_and(|x| x <= 23) => "D09",
        "limit" | "delta" if v.as_u64().is_some_and(|x| x >= 1) => "D09",
        "ran" | "purged"
            if v.as_str().is_some_and(|s| {
                s.len() == 10
                    && s.bytes().enumerate().all(|(i, b)| {
                        if i == 4 || i == 7 {
                            b == b'-'
                        } else {
                            b.is_ascii_digit()
                        }
                    })
            }) =>
        {
            "D09"
        }
        _ => return Err("unknown legacy policy".into()),
    };
    Ok((
        domain,
        serde_json::to_vec(&serde_json::json!({"previous":v,"enabled":false}))?,
    ))
}
#[derive(serde::Deserialize, serde::Serialize)]
struct Settings {
    roots: Vec<String>,
    flows: Vec<String>,
}
#[derive(serde::Deserialize, serde::Serialize)]
struct Scope {
    root: String,
    version: u64,
    archived: bool,
}
fn folded(path: &Path) -> Result<PathBuf> {
    let s = path.to_str().ok_or("unsupported legacy path")?;
    Ok(PathBuf::from(
        s.strip_prefix(r"\\?\").unwrap_or(s).to_lowercase(),
    ))
}

// Historical paths may no longer exist. Never resolve them against the live filesystem.
fn permitted(path: &Path, excluded: &[PathBuf]) -> bool {
    use std::path::{Component, Prefix};
    !path.components().any(|c| match c {
        Component::Prefix(p) => {
            !matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)) || !path.is_absolute()
        }
        Component::ParentDir => true,
        Component::RootDir => !path.is_absolute(),
        Component::Normal(name) => name
            .to_str()
            .is_none_or(|s| s.contains(':') || s.ends_with([' ', '.']) || crate::scan::private(s)),
        Component::CurDir => false,
    }) && folded(path).is_ok_and(|p| !excluded.iter().any(|root| p.starts_with(root)))
}
fn scoped_path(value: &str, excluded: &[PathBuf]) -> bool {
    let path = Path::new(value);
    path.is_absolute() && value.as_bytes().get(1) == Some(&b':') && permitted(path, excluded)
}
// SQLite is allowed to deduplicate hard links, but every name of the
// physical file has to be in scope before SQLite opens it. Keep the parent
// directories pinned while the snapshot is made.
fn check_sqlite_links(path: &Path, file: &File, excluded: &[PathBuf]) -> Result<Vec<File>> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::{
        ERROR_HANDLE_EOF, GetLastError, HANDLE, INVALID_HANDLE_VALUE,
    };
    struct Search(HANDLE);
    impl Drop for Search {
        fn drop(&mut self) {
            unsafe {
                FindClose(self.0);
            }
        }
    }
    let count = crate::scan::links(file)?;
    if count == 1 {
        return Ok(Vec::new());
    }
    if count == 0 {
        return Err("missing migration source".into());
    }
    let absolute = path.canonicalize()?;
    let original = folded(&absolute)?;
    let root = absolute.ancestors().last().ok_or("missing volume")?;
    let name: Vec<u16> = absolute.as_os_str().encode_wide().chain([0]).collect();
    let mut buffer = vec![0u16; 32768];
    let mut length = buffer.len() as u32;
    let search = unsafe { FindFirstFileNameW(name.as_ptr(), 0, &mut length, buffer.as_mut_ptr()) };
    if search == INVALID_HANDLE_VALUE {
        return Err("cannot verify migration aliases".into());
    }
    let search = Search(search);
    let mut parents = std::collections::BTreeSet::new();
    let mut seen = 0;
    let mut found = false;
    loop {
        let end = buffer
            .iter()
            .position(|v| *v == 0)
            .ok_or("unterminated alias")?;
        let relative = String::from_utf16(&buffer[..end]).map_err(|_| "invalid alias")?;
        let relative = Path::new(relative.strip_prefix('\\').ok_or("missing volume root")?);
        if relative.has_root()
            || !relative
                .components()
                .all(|c| matches!(c, std::path::Component::Normal(_)))
        {
            return Err("unsupported alias".into());
        }
        let alias = root.join(relative);
        if !permitted(&alias, excluded) {
            return Err("excluded migration source".into());
        }
        found |= folded(&alias)? == original;
        parents.insert(alias.parent().ok_or("missing alias parent")?.to_owned());
        seen += 1;
        length = buffer.len() as u32;
        if unsafe { FindNextFileNameW(search.0, &mut length, buffer.as_mut_ptr()) } == 0 {
            if unsafe { GetLastError() } != ERROR_HANDLE_EOF {
                return Err("incomplete alias list".into());
            }
            break;
        }
    }
    if !found || seen != count {
        return Err("unconfirmed aliases".into());
    }
    let mut pins = Vec::new();
    for parent in parents {
        pins.extend(crate::scan::local_directory(&parent)?);
    }
    if crate::scan::links(file)? != count {
        return Err("migration aliases changed".into());
    }
    Ok(pins)
}
// SQLite may open these alongside the main database. Unlike the database
// itself, an auxiliary file has no legitimate alias in the import manifest.
fn pin_sidecars(path: &Path) -> Result<Vec<File>> {
    let mut pins = Vec::new();
    for suffix in ["-wal", "-shm", "-journal"] {
        let mut name = path.as_os_str().to_owned();
        name.push(suffix);
        let file = match File::options()
            .access_mode(FILE_READ_ATTRIBUTES)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(&name)
        {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return Err("unavailable migration sidecar".into()),
        };
        let meta = file.metadata()?;
        if !meta.is_file()
            || meta.file_attributes()
                & (FILE_ATTRIBUTE_REPARSE_POINT
                    | FILE_ATTRIBUTE_OFFLINE
                    | FILE_ATTRIBUTE_RECALL_ON_OPEN
                    | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS)
                != 0
            || crate::scan::links(&file)? != 1
        {
            return Err("unsupported migration sidecar".into());
        }
        pins.push(file);
    }
    Ok(pins)
}
fn bounded_source(path: &Path) -> Result<Vec<u8>> {
    let _parents = crate::scan::local_directory(path.parent().ok_or("missing source directory")?)?;
    let f = crate::scan::open(path, false)?;
    if crate::scan::links(&f)? != 1 || f.metadata()?.len() > 4 * 1024 * 1024 {
        return Err("unsupported legacy document".into());
    }
    let mut bytes = Vec::new();
    f.take(4 * 1024 * 1024 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > 4 * 1024 * 1024 {
        return Err("oversized document".into());
    }
    Ok(bytes)
}
fn document(path: &Path) -> Result<Vec<u8>> {
    let bytes = bounded_source(path)?;
    crate::unique::check(&bytes)?;
    Ok(bytes)
}

/// Stable logical source supplied by the binding resolver. Physical identity
/// deduplicates aliases within one freeze, not across unrelated installations.
#[derive(Default)]
pub struct Freeze {
    files: BTreeMap<PhysicalId, Frozen>,
    excluded: Arc<Vec<PathBuf>>,
    _pins: Vec<File>,
}
impl Freeze {
    pub fn with_exclusions(roots: &[PathBuf]) -> Result<Self> {
        let mut freeze = Self::default();
        for root in roots {
            freeze._pins.extend(crate::scan::local_directory(root)?);
            let paths = Arc::make_mut(&mut freeze.excluded);
            paths.push(folded(root)?);
            paths.push(folded(&root.canonicalize()?)?);
        }
        Ok(freeze)
    }

    fn check_source(&self, path: &Path, review: bool) -> Result<Vec<File>> {
        let check = |p: &Path| -> Result<()> {
            // Only preimage::read may open an explicitly named review-<digest>.dpapi.
            let candidate = if review {
                p.parent().ok_or("missing source directory")?
            } else {
                p
            };
            if !permitted(candidate, &self.excluded) {
                return Err("excluded migration source".into());
            }
            Ok(())
        };
        check(path)?;
        let mut pins =
            crate::scan::local_directory(path.parent().ok_or("missing source directory")?)?;
        // Keep the leaf from being swapped between alias validation and opening the reader.
        let leaf = File::options()
            .access_mode(FILE_READ_ATTRIBUTES)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)?;
        if leaf.metadata()?.file_attributes()
            & (FILE_ATTRIBUTE_REPARSE_POINT
                | FILE_ATTRIBUTE_OFFLINE
                | FILE_ATTRIBUTE_RECALL_ON_OPEN
                | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS)
            != 0
        {
            return Err("unsupported source".into());
        }
        pins.push(leaf);
        check(&path.canonicalize()?)?;
        Ok(pins)
    }

    pub fn snapshot(&mut self, path: &Path, source: [u8; 16]) -> Result<&Connection> {
        if source == [0; 16] || !path.is_absolute() {
            return Err("unbound source".into());
        }
        let _parents = self.check_source(path, false)?;
        let _aliases = check_sqlite_links(
            path,
            _parents.last().ok_or("missing source pin")?,
            &self.excluded,
        )?;
        let pin = File::options()
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)?;
        let meta = pin.metadata()?;
        if !meta.is_file()
            || meta.file_attributes()
                & (FILE_ATTRIBUTE_REPARSE_POINT
                    | FILE_ATTRIBUTE_OFFLINE
                    | FILE_ATTRIBUTE_RECALL_ON_OPEN
                    | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS)
                != 0
        {
            return Err("unsupported source".into());
        }
        let mut id = FILE_ID_INFO::default();
        if unsafe {
            GetFileInformationByHandleEx(
                pin.as_raw_handle(),
                FileIdInfo,
                std::ptr::from_mut(&mut id).cast(),
                std::mem::size_of_val(&id) as u32,
            )
        } == 0
        {
            return Err(std::io::Error::last_os_error().into());
        }
        let key = (id.VolumeSerialNumber, id.FileId.Identifier);
        if self
            .files
            .iter()
            .any(|(k, s)| *k != key && s.origin == source)
        {
            return Err("ambiguous source".into());
        }
        let entry = match self.files.entry(key) {
            std::collections::btree_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::btree_map::Entry::Vacant(e) => {
                let _sidecars = pin_sidecars(path)?;
                let from = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
                from.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA query_only=ON; BEGIN")?;
                let mut copy = Connection::open_in_memory()?;
                {
                    let backup = Backup::new(&from, &mut copy)?;
                    loop {
                        match backup.step(128)? {
                            StepResult::Done => break,
                            StepResult::More => continue,
                            _ => return Err("inconsistent freeze".into()),
                        }
                    }
                }
                copy.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA query_only=ON")?;
                let ok: String = copy.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
                if ok != "ok" {
                    return Err("invalid snapshot".into());
                }
                e.insert(Frozen {
                    origin: source,
                    db: copy,
                    _pin: pin,
                    aliases: Default::default(),
                })
            }
        };
        if entry.origin != source {
            return Err("conflicting physical alias".into());
        }
        entry.aliases.insert(path.to_owned());
        Ok(&entry.db)
    }
    pub fn physical_count(&self) -> usize {
        self.files.len()
    }
    pub fn alias_count(&self) -> usize {
        self.files.values().map(|f| f.aliases.len()).sum()
    }
}

#[derive(Default, Debug, PartialEq, Eq)]
pub struct Counts {
    pub source: usize,
    pub imported: usize,
    pub duplicate: usize,
    pub pending: usize,
    pub failed: usize,
}
impl Counts {
    pub fn balanced(&self) -> bool {
        self.source == self.imported + self.duplicate + self.pending + self.failed
    }
}

pub struct Stage(Connection);
#[derive(Debug, PartialEq, Eq)]
pub enum HoldStatus {
    Offline,
    Missing,
    Changed,
    Unsafe,
    Verified,
}

/// Flat hold on an explicitly selected local volume. Never follow a locator
/// outside this directory. A verified digest is not a restoration grant.
pub fn inspect_hold(root: &Path, locator: &str, size: u64, hash: &str) -> Result<HoldStatus> {
    use crate::scan::{links, open, private};
    use HoldStatus::*;
    if !root.is_absolute()
        || locator.is_empty()
        || locator.contains(['/', '\\', ':', '\0'])
        || locator.ends_with(['.', ' '])
        || private(locator)
        || hash.len() != 64
        || !hash.bytes().all(|c| c.is_ascii_hexdigit())
    {
        return Ok(Unsafe);
    }
    let base = locator
        .split('.')
        .next()
        .unwrap()
        .trim_end()
        .to_ascii_uppercase();
    if matches!(
        base.as_str(),
        "CON" | "PRN" | "NUL" | "AUX" | "CONIN$" | "CONOUT$"
    ) || base.starts_with("COM")
        || base.starts_with("LPT")
    {
        return Ok(Unsafe);
    }
    let _dir = match open(root, true) {
        Ok(d) => d,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Offline),
        Err(_) => return Ok(Unsafe),
    };
    let mut f = match open(&root.join(locator), false) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Missing),
        Err(_) => return Ok(Unsafe),
    };
    if links(&f)? != 1 {
        return Ok(Unsafe);
    }
    if f.metadata()?.len() != size {
        return Ok(Changed);
    }
    let mut h = Sha256::new();
    std::io::copy(&mut f, &mut h)?;
    Ok(
        if format!("{:x}", h.finalize()).eq_ignore_ascii_case(hash) {
            Verified
        } else {
            Changed
        },
    )
}
/// Keep this outside the archive while comparing an independent restore.
/// The digest commits to identity, disposition and contents, without retaining payloads.
#[derive(Debug, PartialEq, Eq)]
pub struct Manifest {
    digest: [u8; 32],
    pub counts: BTreeMap<String, (usize, usize)>,
}
impl Stage {
    pub fn manifest(&self) -> Result<Manifest> {
        let integrity: String = self
            .0
            .query_row("PRAGMA integrity_check", [], |row| row.get(0))?;
        if integrity != "ok" {
            return Err("damaged archive".into());
        }
        let mut stmt=self.0.prepare("SELECT origin,domain,old_key,revision,digest,payload,state FROM staged ORDER BY origin,domain,old_key,revision")?;
        let mut rows = stmt.query([])?;
        let mut counts = BTreeMap::new();
        let mut hash = Sha256::new();
        while let Some(row) = rows.next()? {
            let origin: [u8; 16] = row.get(0)?;
            let domain: String = row.get(1)?;
            let key: String = row.get(2)?;
            let revision: i64 = row.get(3)?;
            let digest: [u8; 32] = row.get(4)?;
            let state: String = row.get(6)?;
            if origin == [0; 16]
                || key.is_empty()
                || revision != 1
                || !matches!(state.as_str(), "archived" | "pending")
                || Sha256::digest(row.get_ref(5)?.as_blob()?)[..] != digest
            {
                return Err("unconfirmed archive record".into());
            }
            let frame = serde_json::to_vec(&(origin, &domain, key, revision, digest, &state))?;
            hash.update((frame.len() as u64).to_be_bytes());
            hash.update(frame);
            let tally = counts.entry(domain).or_insert((0, 0));
            if state == "pending" {
                tally.1 += 1
            } else {
                tally.0 += 1
            }
        }
        Ok(Manifest {
            digest: hash.finalize().into(),
            counts,
        })
    }
    /// Restore into a separate inactive database and verify every record
    /// against a witness taken before the copy. Never switch live settings.
    pub fn restore_copy(&self, expected: &Manifest, live: impl Fn() -> bool) -> Result<Self> {
        self.copy_into(Connection::open_in_memory()?, expected, &live)
    }
    /// Disposable rehearsal for the synthetic migration driver. No user
    /// destination, in-place overwrite, persistent export or activation.
    pub fn rehearse_reopen(&self, expected: &Manifest, live: impl Fn() -> bool) -> Result<Self> {
        if !live() || self.manifest()? != *expected {
            return Err("invalid backup witness".into());
        }
        let dir = tempfile::tempdir()?;
        let _root = crate::scan::local_directory(dir.path())?;
        let path = dir.path().join("archive.sqlite");
        let pin = File::options()
            .create_new(true)
            .read(true)
            .write(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .open(&path)?;
        let disk = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        disk.execute_batch("PRAGMA journal_mode=DELETE; PRAGMA synchronous=FULL")?;
        let saved = self.copy_into(disk, expected, &live)?;
        saved.0.close().map_err(|(_, err)| err)?;
        pin.sync_all()?;
        if !live() {
            return Err("reopen interrupted".into());
        }
        let reopened = Self(Connection::open_with_flags(
            &path,
            OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?);
        if reopened.manifest()? != *expected {
            return Err("disk witness mismatch".into());
        }
        let restored = reopened.restore_copy(expected, live)?;
        drop((reopened, pin, _root));
        dir.close()?;
        Ok(restored)
    }
    fn copy_into(
        &self,
        mut copy: Connection,
        expected: &Manifest,
        live: &impl Fn() -> bool,
    ) -> Result<Self> {
        {
            let backup = Backup::new(&self.0, &mut copy)?;
            loop {
                if !live() {
                    return Err("restore interrupted".into());
                }
                match backup.step(64)? {
                    StepResult::Done => break,
                    StepResult::More => continue,
                    _ => return Err("restore busy".into()),
                }
            }
        }
        let restored = Self(copy);
        if &restored.manifest()? != expected || !live() {
            return Err("restore mismatch".into());
        }
        Ok(restored)
    }
    /// This is a private archive only. Never interpreted as settings or jobs.
    pub fn create() -> Result<Self> {
        Self::initialize(Connection::open_in_memory()?)
    }
    fn initialize(c: Connection) -> Result<Self> {
        c.execute_batch(
            "CREATE TABLE staged(
        origin BLOB NOT NULL,domain TEXT NOT NULL,old_key TEXT NOT NULL,revision INTEGER NOT NULL,
        digest BLOB NOT NULL,payload BLOB NOT NULL,state TEXT NOT NULL,
        PRIMARY KEY(origin,domain,old_key,revision))",
        )?;
        Ok(Self(c))
    }
    pub fn count(&self) -> Result<usize> {
        Ok(self
            .0
            .query_row("SELECT count(*) FROM staged", [], |r| r.get(0))?)
    }
    pub fn pending(&self) -> Result<usize> {
        Ok(self.0.query_row(
            "SELECT count(*) FROM staged WHERE state='pending'",
            [],
            |r| r.get(0),
        )?)
    }
    /// Opaque archive lookup. Never used to recreate grants or run a command.
    pub fn archived(&self, origin: [u8; 16], domain: &str, key: &str) -> Result<Option<Vec<u8>>> {
        let data=self.0.query_row("SELECT payload,digest FROM staged WHERE origin=? AND domain=? AND old_key=? AND revision=1",
            params![origin,domain,key],|r|Ok((r.get::<_,Vec<u8>>(0)?,r.get::<_,[u8;32]>(1)?))).optional()?;
        match data {
            Some((bytes, hash)) if Sha256::digest(&bytes)[..] == hash => Ok(Some(bytes)),
            None => Ok(None),
            _ => Err("damaged archived payload".into()),
        }
    }
    pub fn import(
        &mut self,
        freeze: &mut Freeze,
        path: &Path,
        origin: [u8; 16],
        kind: Kind,
        live: impl Fn() -> bool,
    ) -> Result<Counts> {
        if !live() {
            return Err("cancelled".into());
        }
        if !path.is_absolute() || origin == [0; 16] {
            return Err("unbound source".into());
        }
        let excluded = freeze.excluded.clone();
        // SQLite sources are checked by snapshot itself, including direct callers.
        let _pins = match kind {
            Kind::Activity
            | Kind::Timeline
            | Kind::Actions
            | Kind::PublicReviews
            | Kind::InternalReviews
            | Kind::Public
            | Kind::Internal => Vec::new(),
            _ => freeze.check_source(path, matches!(kind, Kind::Review))?,
        };
        let tx = self.0.transaction()?;
        let mut n = Counts::default();
        let mut add = |domain: &str, key: String, payload: Vec<u8>, pending: bool| -> Result<()> {
            if !live() {
                return Err("cancelled".into());
            }
            n.source += 1;
            if key.is_empty() {
                n.failed += 1;
                return Ok(());
            }
            let digest: [u8; 32] = Sha256::digest(&payload).into();
            let status = if pending { "pending" } else { "archived" };
            let old=tx.query_row("SELECT digest,state,payload=?4 FROM staged WHERE origin=?1 AND domain=?2 AND old_key=?3 AND revision=1",params![origin,domain,key,payload],|r|Ok((r.get::<_,[u8;32]>(0)?,r.get::<_,String>(1)?,r.get::<_,bool>(2)?))).optional()?;
            if let Some((hash, state, same)) = old {
                if hash != digest || state != status || !same {
                    n.failed += 1
                } else {
                    n.duplicate += 1
                }
            } else {
                tx.execute(
                    "INSERT INTO staged VALUES(?,?,?,1,?,?,?)",
                    params![origin, domain, key, digest, payload, status],
                )?;
                if pending {
                    n.pending += 1
                } else {
                    n.imported += 1
                }
            }
            Ok(())
        };
        match kind {
            Kind::Review => {
                let (key, ciphertext) = preimage::read(path)?;
                // Retain original encryption and batch state. No rollback
                // authority transfers and no decrypted payload enters SQLite.
                add("D12", key, ciphertext, true)?;
            }
            Kind::Installation
            | Kind::Provider
            | Kind::Manifest
            | Kind::Development
            | Kind::Home => {
                let (domain, row, pending) = reference(kind, &document(path)?, &excluded)?;
                add(
                    domain,
                    "reference".into(),
                    serde_json::to_vec(&row)?,
                    pending,
                )?;
            }
            Kind::Bench => {
                let notes: BTreeMap<String, String> = serde_json::from_slice(&document(path)?)?;
                for (location, note) in notes {
                    if !scoped_path(&location, &excluded) || note.len() > 16384 {
                        return Err("invalid benchmark".into());
                    }
                    add("D06", location, note.into_bytes(), false)?
                }
            }
            Kind::Trees => {
                let trees: Trees = serde_json::from_slice(&document(path)?)?;
                for (location, (_, total, deps, _, _)) in trees.rows {
                    if trees.time == 0 || !scoped_path(&location, &excluded) || deps > total {
                        return Err("invalid inventory".into());
                    }
                    add(
                        "D07",
                        location,
                        serde_json::to_vec(&(trees.time, total, deps))?,
                        false,
                    )?
                }
            }
            Kind::Jobs => {
                let jobs: BTreeMap<String, LegacyJob> = serde_json::from_slice(&document(path)?)?;
                for (id, j) in jobs {
                    if j.id != id
                        || id.len() > 128
                        || !id
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
                        || !matches!(j.mode.as_str(), "full" | "incremental")
                    {
                        return Err("invalid legacy job".into());
                    }
                    let state = match j.state.as_str() {
                        "done" | "cancelled" | "failed" => j.state.as_str(),
                        "running" | "interrupted" => "unknown",
                        _ => return Err("unknown legacy job state".into()),
                    };
                    add(
                        "D10",
                        id,
                        serde_json::to_vec(&(j.mode, &j.state, state))?,
                        state == "unknown",
                    )?
                }
            }
            Kind::Settings => {
                let config: Settings = serde_json::from_slice(&document(path)?)?;
                if !config
                    .roots
                    .iter()
                    .chain(&config.flows)
                    .all(|s| scoped_path(s, &excluded))
                {
                    return Err("unsupported local reference".into());
                }
                add("D01", "paths".into(), serde_json::to_vec(&config)?, false)?;
            }
            Kind::KnownRuntime => {
                for id in serde_json::from_slice::<Vec<String>>(&document(path)?)? {
                    if id.len() > 256 || id.chars().any(char::is_control) {
                        return Err("invalid runtime id".into());
                    }
                    add("D05", id, Vec::new(), false)?;
                }
            }
            Kind::Scopes => {
                for (key, s) in serde_json::from_slice::<BTreeMap<String, Scope>>(&document(path)?)?
                {
                    if s.version == 0 || !scoped_path(&s.root, &excluded) {
                        return Err("invalid project reference".into());
                    }
                    add("D11", key, serde_json::to_vec(&s)?, true)?;
                }
            }
            Kind::Activity => {
                let c = freeze.snapshot(path, origin)?;
                let mut q=c.prepare("SELECT event,device,project,task,execution,actor,action,state,at,sent FROM events ORDER BY rowid")?;
                let mut rows = q.query([])?;
                while let Some(r) = rows.next()? {
                    let sent: i64 = r.get(9)?;
                    if !matches!(sent, 0 | 1) {
                        return Err("unknown acknowledgement".into());
                    }
                    let data = serde_json::to_vec(&(
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, String>(5)?,
                        r.get::<_, String>(6)?,
                        r.get::<_, String>(7)?,
                        r.get::<_, i64>(8)?,
                        sent,
                    ))?;
                    add("D14", r.get(0)?, data, sent == 0)?;
                }
            }
            Kind::Timeline => {
                let c = freeze.snapshot(path, origin)?;
                let mut q = c.prepare("SELECT id,scope,t,payload FROM snapshots ORDER BY id")?;
                let mut rows = q.query([])?;
                while let Some(row) = rows.next()? {
                    let compressed: Vec<u8> = row.get(3)?;
                    let mut raw = Vec::new();
                    let mut decoder = flate2::read::ZlibDecoder::new(&compressed[..]);
                    (&mut decoder)
                        .take(16 * 1024 * 1024 + 1)
                        .read_to_end(&mut raw)?;
                    if raw.len() > 16 * 1024 * 1024 || decoder.total_in() != compressed.len() as u64
                    {
                        return Err("invalid timeline payload".into());
                    }
                    crate::unique::check(&raw)?;
                    let entries: BTreeMap<String, u64> = serde_json::from_slice(&raw)?;
                    let scope: String = row.get(1)?;
                    let base = Path::new(&scope);
                    if !permitted(base, &excluded)
                        || entries.keys().any(|key| {
                            !permitted(Path::new(key), &excluded)
                                || (base.is_absolute() && !permitted(&base.join(key), &excluded))
                        })
                    {
                        return Err("excluded timeline reference".into());
                    }
                    let mut data = serde_json::to_vec(&(scope, row.get::<_, f64>(2)?))?;
                    data.push(0);
                    data.extend(compressed);
                    add("D02", row.get::<_, i64>(0)?.to_string(), data, false)?;
                }
            }
            Kind::Actions => {
                let c = freeze.snapshot(path, origin)?;
                let mut prefs=c.prepare("SELECT k,v FROM prefs WHERE k IN ('armed','auto_sessions','daily','expiry','startup','hour','limit','delta','ran','purged')")?;
                let mut rows = prefs.query([])?;
                while let Some(row) = rows.next()? {
                    let k: String = row.get(0)?;
                    let (domain, bytes) = historical_pref(&k, &row.get::<_, String>(1)?)?;
                    add(domain, k, bytes, false)?
                }
                let mut rules = c.prepare("SELECT path,rule FROM rules")?;
                let mut rows = rules.query([])?;
                while let Some(row) = rows.next()? {
                    if !permitted(Path::new(&row.get::<_, String>(0)?), &excluded) {
                        return Err("excluded rule reference".into());
                    }
                    add(
                        "D03",
                        row.get(0)?,
                        row.get::<_, String>(1)?.into_bytes(),
                        false,
                    )?
                }
                // Keep physical objects in place pending a separately authorized reconciliation.
                let mut vault = c.prepare(
                    "SELECT id,t,path,location,bytes,allocated,hash,state,kind,source FROM vault",
                )?;
                let mut rows = vault.query([])?;
                while let Some(r) = rows.next()? {
                    for column in [2, 3] {
                        if !permitted(Path::new(&r.get::<_, String>(column)?), &excluded) {
                            return Err("excluded vault reference".into());
                        }
                    }
                    let data = serde_json::to_vec(&(
                        r.get::<_, f64>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, u64>(4)?,
                        r.get::<_, Option<u64>>(5)?,
                        r.get::<_, String>(6)?,
                        r.get::<_, String>(7)?,
                        r.get::<_, String>(8)?,
                        r.get::<_, String>(9)?,
                    ))?;
                    add("D04", r.get(0)?, data, true)?;
                }
            }
            Kind::PublicReviews | Kind::InternalReviews => {
                let c = freeze.snapshot(path, origin)?;
                // Pending reports stay at the original location. Do not copy
                // their contents or infer that a missing ACK permits resending.
                let mut q =
                    c.prepare("SELECT id,version,report IS NOT NULL,delivered FROM reviews")?;
                let mut rows = q.query([])?;
                let variant = if matches!(kind, Kind::PublicReviews) {
                    "public"
                } else {
                    "internal"
                };
                while let Some(r) = rows.next()? {
                    let version: String = r.get(1)?;
                    if version.is_empty() || version.len() > 512 {
                        return Err("invalid review version".into());
                    }
                    let status = match (r.get::<_, bool>(2)?, r.get::<_, i64>(3)?) {
                        (false, 1) => "delivered",
                        (false, 0) => "unknown",
                        (true, 0) => "pending_ack",
                        _ => return Err("inconsistent review delivery".into()),
                    };
                    add(
                        "D18",
                        r.get(0)?,
                        serde_json::to_vec(&(variant, version, status))?,
                        status != "delivered",
                    )?;
                }
            }
            Kind::Public | Kind::Internal => {
                let c = freeze.snapshot(path, origin)?;
                let mut q =
                    c.prepare("SELECT id,owner,request,digest,phase,operationId FROM executions")?;
                let mut rows = q.query([])?;
                while let Some(r) = rows.next()? {
                    let phase: String = r.get(4)?;
                    let data = serde_json::to_vec(&(
                        if matches!(kind, Kind::Public) {
                            "public"
                        } else {
                            "internal"
                        },
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        &phase,
                        r.get::<_, Option<String>>(5)?,
                    ))?;
                    add("D18", r.get(0)?, data, phase != "closed")?;
                }
                if c.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='closing' AND type='table')",[],|row|row.get::<_,bool>(0))? {
                    // Closing is an optional legacy table. Never inspect a PID
                    // list or ask a former terminal host to complete a close.
                    let mut q=c.prepare("SELECT id FROM closing")?;
                    let mut rows=q.query([])?;
                    while let Some(row)=rows.next()? {
                        add("D20",row.get(0)?,b"close_unconfirmed".to_vec(),true)?;
                    }
                }
            }
        }
        if !live() || !n.balanced() {
            return Err("interrupted or inconsistent".into());
        }
        if n.failed > 0 {
            // Conflict rolls back this entire source batch.
            n.failed += n.imported + n.pending;
            n.imported = 0;
            n.pending = 0;
        } else {
            tx.commit()?
        }
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell, fs, process::Command};

    #[test]
    fn excluded_action_paths_do_not_archive_earlier_preferences() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        for column in ["rules", "path", "location"] {
            let file = tmp.path().join(format!("{column}.db"));
            let db = Connection::open(&file)?;
            db.execute_batch("CREATE TABLE prefs(k,v);
                INSERT INTO prefs VALUES('armed','true');
                CREATE TABLE rules(path,rule);
                CREATE TABLE vault(id,t,path,location,bytes,allocated,hash,state,kind,source);
                INSERT INTO vault VALUES('a',1,'restore','item',7,NULL,'hash','held','test','local');")?;
            let marker = r"C:\test\.DsH\external-marker-76934";
            let sql = match column {
                "rules" => "INSERT INTO rules VALUES(?1,'exclude')",
                "path" => "UPDATE vault SET path=?1",
                _ => "UPDATE vault SET location=?1",
            };
            db.execute(sql, [marker])?;
            drop(db);
            let mut stage = Stage::create()?;
            let err = stage
                .import(
                    &mut Freeze::default(),
                    &file,
                    [1; 16],
                    Kind::Actions,
                    || true,
                )
                .err()
                .unwrap();
            assert!(matches!(
                err.to_string().as_str(),
                "excluded rule reference" | "excluded vault reference"
            ));
            assert_eq!(stage.count()?, 0);
        }
        Ok(())
    }

    #[test]
    fn sqlite_sidecars_reject_links_but_keep_committed_wal_rows() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path();
        let private = root.join("sessions");
        fs::create_dir(&private)?;
        let marker = private.join("private");
        fs::write(&marker, b"external-marker-76934")?;
        let mut freeze = Freeze::default();
        for suffix in ["-wal", "-shm", "-journal"] {
            let db = root.join(format!("legacy{suffix}.sqlite"));
            Connection::open(&db)?.execute_batch("CREATE TABLE sample(i INTEGER)")?;
            let mut sidecar = db.as_os_str().to_owned();
            sidecar.push(suffix);
            fs::hard_link(&marker, &sidecar)?;
            assert_eq!(
                freeze
                    .snapshot(&db, [1; 16])
                    .err()
                    .map(|e| e.to_string())
                    .as_deref(),
                Some("unsupported migration sidecar")
            );
        }
        assert_eq!(freeze.physical_count(), 0);
        let path = root.join("live.sqlite");
        let writer = Connection::open(&path)?;
        writer.execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0; CREATE TABLE sample(i INTEGER); INSERT INTO sample VALUES(42); BEGIN IMMEDIATE; INSERT INTO sample VALUES(43)")?;
        let db = freeze.snapshot(&path, [2; 16])?;
        assert_eq!(
            db.query_row("SELECT sum(i) FROM sample", [], |row| row.get::<_, i64>(0))?,
            42
        );
        writer.execute_batch("ROLLBACK")?;
        Ok(())
    }

    #[test]
    fn sqlite_aliases_respect_builtin_and_custom_exclusions() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path();
        let custom = root.join("PrivateHome");
        fs::create_dir(&custom)?;
        let mut freeze = Freeze::with_exclusions(std::slice::from_ref(&custom))?;
        for (i, private) in [custom, root.join(".CoDeX/sessions")].iter().enumerate() {
            fs::create_dir_all(private)?;
            let source = private.join("session.sqlite");
            Connection::open(&source)?.execute_batch("CREATE TABLE sample(note TEXT); INSERT INTO sample VALUES('external-marker-76934')")?;
            let alias = root.join(format!("public-{i}.sqlite"));
            fs::hard_link(&source, &alias)?;
            let result = freeze.snapshot(&alias, [1; 16]);
            assert_eq!(
                result.err().map(|e| e.to_string()).as_deref(),
                Some("excluded migration source")
            );
            assert_eq!(freeze.physical_count(), 0);
        }
        let source = root.join("valid.sqlite");
        Connection::open(&source)?.execute_batch("CREATE TABLE ok(id INTEGER)")?;
        let alias = root.join("valid-copy.sqlite");
        fs::hard_link(&source, &alias)?;
        freeze.snapshot(&source, [2; 16])?;
        freeze.snapshot(&alias, [2; 16])?;
        assert_eq!((freeze.physical_count(), freeze.alias_count()), (1, 2));
        Ok(())
    }

    #[test]
    fn migration_excludes_private_sources_and_rolls_back_references() -> Result<()> {
        use std::io::Write;
        let tmp = tempfile::tempdir()?;
        let root = tmp.path();
        let custom = root.join("PrivateHome");
        let marker = "external-marker-76934";
        fs::create_dir(&custom)?;
        let mut freeze = Freeze::with_exclusions(std::slice::from_ref(&custom))?;
        let mut stage = Stage::create()?;
        for dir in [
            root.join(".CoDeX/sessions"),
            root.join(".dsh"),
            custom.clone(),
        ] {
            fs::create_dir_all(&dir)?;
            let src = dir.join(format!("{marker}.json"));
            fs::write(&src, serde_json::to_vec(&[marker])?)?;
            let err = stage
                .import(&mut freeze, &src, [1; 16], Kind::KnownRuntime, || true)
                .err()
                .unwrap();
            assert_eq!(err.to_string(), "excluded migration source");
            assert!(freeze.snapshot(&dir.join("missing.db"), [1; 16]).is_err());
        }
        assert_eq!(freeze.physical_count(), 0);
        let src = root.join("bench.json");
        let allowed = root.join("PrivateHome-copy");
        let denied = root.join("privatehome").join(marker);
        fs::write(
            &src,
            serde_json::to_vec(&BTreeMap::from([
                (root.join("a"), "safe"),
                (denied.clone(), marker),
            ]))?,
        )?;
        assert!(
            stage
                .import(&mut freeze, &src, [2; 16], Kind::Bench, || true)
                .is_err()
        );
        assert_eq!(stage.count()?, 0);
        fs::write(
            &src,
            serde_json::to_vec(&BTreeMap::from([(allowed, "safe")]))?,
        )?;
        stage.import(&mut freeze, &src, [2; 16], Kind::Bench, || true)?;
        let before = stage.manifest()?;
        let timeline = root.join("history.sqlite");
        let db = Connection::open(&timeline)?;
        db.execute_batch(
            "CREATE TABLE snapshots(id INTEGER PRIMARY KEY, scope TEXT,t REAL,payload BLOB)",
        )?;
        for key in ["safe", denied.to_str().unwrap()] {
            let mut writer = flate2::write::ZlibEncoder::new(Vec::new(), Default::default());
            writer.write_all(&serde_json::to_vec(&BTreeMap::from([(key, 1)]))?)?;
            db.execute(
                "INSERT INTO snapshots(scope,t,payload) VALUES('local',1,?1)",
                [writer.finish()?],
            )?;
        }
        drop(db);
        let err = stage
            .import(&mut freeze, &timeline, [3; 16], Kind::Timeline, || true)
            .err()
            .unwrap();
        assert_eq!(err.to_string(), "excluded timeline reference");
        assert!(stage.manifest()? == before);
        assert_eq!(stage.restore_copy(&before, || true)?.count()?, 1);
        Ok(())
    }

    #[test]
    fn restored_data_requires_original_contents_and_disposition() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let src = tmp.path().join("known_runtime.json");
        fs::write(&src, br#"["one","two"]"#)?;
        let mut stage = Stage::create()?;
        let mut freeze = Freeze::default();
        let load =
            |s: &mut Stage, f: &mut Freeze| s.import(f, &src, [5; 16], Kind::KnownRuntime, || true);
        load(&mut stage, &mut freeze)?;
        let witness = stage.manifest()?;
        for stop in 1..=6 {
            let ticks = std::cell::Cell::new(0);
            assert!(
                stage
                    .rehearse_reopen(&witness, || {
                        ticks.set(ticks.get() + 1);
                        ticks.get() < stop
                    })
                    .is_err()
            );
            assert_eq!(stage.manifest()?, witness);
        }
        assert_eq!(
            stage.rehearse_reopen(&witness, || true)?.manifest()?,
            witness
        );
        assert!(stage.restore_copy(&witness, || false).is_err());
        for sql in [
            "UPDATE staged SET state='pending'",
            "UPDATE staged SET old_key='other' WHERE old_key='one'",
            "DELETE FROM staged WHERE old_key='two'",
        ] {
            let other = stage.restore_copy(&witness, || true)?;
            other.0.execute(sql, [])?;
            assert!(other.rehearse_reopen(&witness, || true).is_err());
            assert!(other.restore_copy(&witness, || true).is_err());
        }
        stage
            .0
            .execute("UPDATE staged SET payload=x'01' WHERE old_key='one'", [])?;
        assert!(stage.archived([5; 16], "D05", "one").is_err());
        assert!(stage.restore_copy(&witness, || true).is_err());
        let result = load(&mut stage, &mut freeze)?;
        assert_eq!((result.duplicate, result.failed), (1, 1));
        assert!(result.balanced());
        Ok(())
    }
    #[test]
    fn crash_mid_source() -> Result<()> {
        if crate::names::env_var("WUMODE_STAGING_FIXTURE", "WITCHUP_STAGING_FIXTURE").as_deref() != Ok("crash") {
            return Ok(());
        }
        let d = std::env::current_dir()?;
        let path = d.join("stage.sqlite");
        File::options().create_new(true).write(true).open(&path)?;
        let c = Connection::open(path)?;
        c.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; PRAGMA cache_size=2; PRAGMA wal_autocheckpoint=0")?;
        let mut stage = Stage::initialize(c)?;
        let mut freeze = Freeze::default();
        stage.import(
            &mut freeze,
            &d.join("known_runtime.json"),
            [1; 16],
            Kind::KnownRuntime,
            || true,
        )?;
        let count = Cell::new(0);
        stage.import(
            &mut freeze,
            &d.join("jobs.json"),
            [2; 16],
            Kind::Jobs,
            || {
                count.set(count.get() + 1);
                if count.get() == 700 {
                    std::process::exit(41)
                }
                true
            },
        )?;
        panic!("interruption was not reached")
    }
    #[test]
    fn durable_interruption_recovery() -> Result<()> {
        let d = tempfile::tempdir()?;
        let runtime = d.path().join("known_runtime.json");
        let jobs = d.path().join("jobs.json");
        fs::write(&runtime, br#"["only-fixture"]"#)?;
        let rows:BTreeMap<_,_>=(0..1000).map(|i|{
            let id=format!("job-{i}");
            (id.clone(),serde_json::json!({"id":id,"mode":"full","state":if i%2==0{"running"}else{"cancelled"},"message":"excluded-marker"}))
        }).collect();
        let data = serde_json::to_vec(&rows)?;
        fs::write(&jobs, &data)?;
        let status = Command::new(std::env::current_exe()?)
            .current_dir(d.path())
            .env("WUMODE_STAGING_FIXTURE", "crash")
            .args(["--exact", "migration::tests::crash_mid_source"])
            .status()?;
        assert_eq!(status.code(), Some(41));
        let path = d.path().join("stage.sqlite");
        assert!(d.path().join("stage.sqlite-wal").metadata()?.len() > 32);
        for pass in 0..3 {
            let c = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
            assert_eq!(
                c.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))?,
                "ok"
            );
            let mut s = Stage(c);
            if pass == 0 {
                assert_eq!(s.count()?, 1)
            }
            let mut f = Freeze::default();
            let done = s.import(&mut f, &runtime, [1; 16], Kind::KnownRuntime, || true)?;
            assert_eq!(done.duplicate, 1);
            let result = s.import(&mut f, &jobs, [2; 16], Kind::Jobs, || true)?;
            assert!(result.balanced());
            if pass == 0 {
                assert_eq!((result.imported, result.pending), (500, 500))
            } else {
                assert_eq!(result.duplicate, 1000)
            }
            assert_eq!((s.count()?, s.pending()?), (1001, 500));
            assert_eq!(
                s.archived([2; 16], "D10", "job-0")?.unwrap(),
                br#"["full","running","unknown"]"#
            );
        }
        assert_eq!(fs::read(jobs)?, data);
        assert_eq!(fs::read(runtime)?, br#"["only-fixture"]"#);
        assert!(!fs::read(path)?.windows(15).any(|s| s == b"excluded-marker"));
        Ok(())
    }
    #[test]
    fn contradictory_review_state_rolls_back_whole_batch() -> Result<()> {
        let d = tempfile::tempdir()?;
        let path = d.path().join("reviews.sqlite");
        let source = Connection::open(&path)?;
        source.execute_batch(
            "CREATE TABLE reviews(id TEXT PRIMARY KEY,version TEXT,report TEXT,delivered INTEGER);
        INSERT INTO reviews VALUES('ok','v1',NULL,1),('contradiction','v1','excluded-marker',1)",
        )?;
        drop(source);
        let original = fs::read(&path)?;
        let mut stage = Stage::create()?;
        assert!(
            stage
                .import(
                    &mut Freeze::default(),
                    &path,
                    [1; 16],
                    Kind::PublicReviews,
                    || true
                )
                .is_err()
        );
        assert_eq!(stage.count()?, 0);
        assert_eq!(original, fs::read(path)?);
        Ok(())
    }
    #[test]
    fn reject_invalid_preferences_and_job_modes() -> Result<()> {
        assert!(historical_pref("hour", "24").is_err());
        assert!(historical_pref("daily", "1").is_err());
        assert!(historical_pref("other", "true").is_err());
        let d = tempfile::tempdir()?;
        let p = d.path().join("jobs.json");
        let mut stage = Stage::create()?;
        for bytes in [
            r#"{"x":{"id":"x","mode":"quick","state":"done"}}"#,
            r#"{"x":{"id":"z","mode":"full","state":"done"}}"#,
            r#"{"x":{"id":"x","mode":"full","state":"anything"}}"#,
        ] {
            fs::write(&p, bytes)?;
            assert!(
                stage
                    .import(&mut Freeze::default(), &p, [1; 16], Kind::Jobs, || true)
                    .is_err()
            );
            assert_eq!(stage.count()?, 0);
        }
        Ok(())
    }
}
