//! User-selected, content-verified moves and separately confirmed disposal.
#[path = "activity.rs"]
pub mod activity;
#[path = "leftovers.rs"]
pub mod leftovers;
#[path = "preference.rs"]
mod preference;
#[path = "purge.rs"]
mod purge;
#[path = "weight.rs"]
pub mod weight;
use super::*;
pub use preference::prefer;
pub use purge::{Disposal, Mode};
use rusqlite::Connection;
use serde::Serialize;
use std::os::windows::ffi::OsStrExt;

fn database(dir: &Path) -> Result<Connection> {
    let c = control(dir)?;
    c.execute_batch("CREATE TABLE IF NOT EXISTS weight_receipts(hold INTEGER PRIMARY KEY,sealed BLOB NOT NULL);
      CREATE TABLE IF NOT EXISTS cleanup_rules(
      id INTEGER PRIMARY KEY AUTOINCREMENT,path TEXT UNIQUE,kind TEXT NOT NULL,identity BLOB NOT NULL);
      CREATE TABLE IF NOT EXISTS cleanup_audit(
      id INTEGER PRIMARY KEY,object TEXT NOT NULL,action TEXT NOT NULL,outcome TEXT NOT NULL,
      at INTEGER NOT NULL DEFAULT(unixepoch()));
      CREATE TABLE IF NOT EXISTS cleanup_links(operation INTEGER PRIMARY KEY,hold INTEGER UNIQUE NOT NULL);
      CREATE TABLE IF NOT EXISTS local_holds(
      id INTEGER PRIMARY KEY AUTOINCREMENT,scope BLOB NOT NULL,relative TEXT NOT NULL,
      stamp BLOB NOT NULL,digest BLOB NOT NULL,bytes INTEGER NOT NULL,
      token TEXT UNIQUE NOT NULL,phase TEXT NOT NULL,at INTEGER DEFAULT(unixepoch()));")?;
    Ok(c)
}
#[derive(Serialize, Clone, PartialEq, Eq)]
pub struct Rule {
    pub id: i64,
    pub path: String,
    pub kind: String,
    pub expires: Option<i64>,
    #[serde(skip)]
    identity: Vec<u8>,
}
#[derive(Serialize)]
pub struct Held {
    pub id: i64,
    pub relative: String,
    pub bytes: u64,
    pub phase: String,
    pub at: i64,
}
#[derive(Serialize)]
pub struct Audit {
    id: i64,
    object: String,
    action: String,
    outcome: String,
    at: i64,
}
pub(crate) fn audited<T>(
    dir: &Path,
    object: String,
    action: &str,
    work: impl FnOnce() -> Result<T>,
) -> Result<T> {
    tracked(dir, object, action, |_| work())
}
fn tracked<T>(
    dir: &Path,
    object: String,
    action: &str,
    work: impl FnOnce(i64) -> Result<T>,
) -> Result<T> {
    let c = database(dir)?;
    c.execute(
        "INSERT INTO cleanup_audit(object,action,outcome) VALUES(?,?,'unconfirmed')",
        params![object, action],
    )?;
    let op = c.last_insert_rowid();
    let result = work(op);
    c.execute(
        "UPDATE cleanup_audit SET outcome=? WHERE id=?",
        params![if result.is_ok() { "verified" } else { "failed" }, op],
    )?;
    result
}
fn cancelled(dir: &Path, object: String, action: &str) -> Result<()> {
    database(dir)?.execute(
        "INSERT INTO cleanup_audit(object,action,outcome) VALUES(?,?,'cancelled')",
        params![object, action],
    )?;
    Ok(())
}
pub fn cancel_restore(dir: &Path, id: i64) -> Result<()> {
    cancelled(dir, format!("#{id}"), "restore")
}
#[derive(Serialize)]
pub struct Records {
    pub audit: Vec<Audit>,
    pub rules: Vec<Rule>,
    pub holds: Vec<Held>,
    pub recoverable: Vec<weight::recovery::Available>,
}
pub(crate) fn rules(c: &Connection) -> Result<Vec<Rule>> {
    list_rules(c, false)
}
fn list_rules(c: &Connection, include_expired: bool) -> Result<Vec<Rule>> {
    Ok(
        c.prepare("SELECT id,path,kind,identity,NULL FROM cleanup_rules UNION ALL SELECT -id,path,kind,identity,expires FROM file_preferences WHERE ? OR expires IS NULL OR expires>unixepoch() ORDER BY path,id")?
            .query_map([include_expired], |r| {
                Ok(Rule {
                    expires:r.get(4)?,
                    id: r.get(0)?,
                    path: r.get(1)?,
                    kind: r.get(2)?,
                    identity: r.get(3)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?,
    )
}
#[derive(Serialize)]
pub struct Operation {
    pub audit: Audit,
    pub hold: Option<i64>,
    pub phase: Option<String>,
}
pub fn operation(dir: &Path, id: i64) -> Result<Operation> {
    if id <= 0 {
        return Err("invalid operation".into());
    }
    Ok(database(dir)?.query_row("SELECT a.id,a.object,a.action,a.outcome,a.at,h.id,h.phase FROM cleanup_audit a LEFT JOIN cleanup_links l ON l.operation=a.id LEFT JOIN local_holds h ON h.id=CASE WHEN a.action IN ('restore','expire','purge','low') AND a.object GLOB '#[0-9]*' THEN CAST(substr(a.object,2) AS INTEGER) ELSE l.hold END WHERE a.id=?",[id],|r|Ok(Operation{audit:Audit{id:r.get(0)?,object:r.get(1)?,action:r.get(2)?,outcome:r.get(3)?,at:r.get(4)?},hold:r.get(5)?,phase:r.get(6)?}))?)
}
pub fn records(dir: &Path) -> Result<Records> {
    let c = database(dir)?;
    let holds=c.prepare("SELECT id,relative,bytes,phase,at FROM local_holds WHERE phase NOT IN ('restored','purged','downloaded') ORDER BY id DESC")?.query_map([],|r|Ok(Held{id:r.get(0)?,relative:r.get(1)?,bytes:r.get(2)?,phase:r.get(3)?,at:r.get(4)?}))?.collect::<rusqlite::Result<_>>()?;
    let audit = c
        .prepare(
            "SELECT id,object,action,outcome,at FROM cleanup_audit ORDER BY id DESC LIMIT 100",
        )?
        .query_map([], |r| {
            Ok(Audit {
                id: r.get(0)?,
                object: r.get(1)?,
                action: r.get(2)?,
                outcome: r.get(3)?,
                at: r.get(4)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(Records {
        audit,
        rules: list_rules(&c, true)?,
        holds,
        recoverable: weight::recovery::available(&c)?,
    })
}
pub(crate) fn exclusions(dir: &Path) -> Result<Vec<PathBuf>> {
    Ok(rules(&database(dir)?)?
        .into_iter()
        .filter(|r| r.kind != "allow")
        .map(|r| PathBuf::from(r.path))
        .collect())
}
pub(crate) fn blocked(p: &Path) -> bool {
    p.components().any(|c| {
        let v = c.as_os_str().to_string_lossy().to_lowercase();
        private(&v)
            || matches!(
                v.as_str(),
                "windows"
                    | "program files"
                    | "program files (x86)"
                    | "programdata"
                    | "system volume information"
                    | "$recycle.bin"
                    | "outputs"
                    | "inputs"
                    | "desktop"
                    | "documents"
                    | "pictures"
                    | "xwechat_files"
                    | "tencent files"
                    | "onedrive"
                    | "blobs"
                    | "snapshots"
                    | "worktrees"
            )
    })
}
pub fn add(dir: &Path, path: &Path, kind: &str) -> Result<()> {
    let g = Grant::local(path, &[dir.to_owned()], false)?;
    if !matches!(kind, "allow" | "protect" | "exclude")
        || g.root.parent().and_then(Path::parent).is_none()
        || (kind == "allow"
            && (blocked(&g.root)
                || std::env::var_os("USERPROFILE")
                    .and_then(|v| fs::canonicalize(v).ok())
                    .is_none_or(|home| home.starts_with(&g.root))))
    {
        return Err("invalid rule".into());
    }
    let path = g.root.to_str().ok_or("unsupported path")?.to_lowercase();
    let changed = database(dir)?.execute(
        "INSERT INTO cleanup_rules(path,kind,identity) VALUES(?,?,?)
         ON CONFLICT(path) DO UPDATE SET kind=excluded.kind,identity=excluded.identity,id=excluded.id
         WHERE cleanup_rules.kind='allow' OR excluded.kind!='allow'",
        params![path,kind,g.scope()?],
    )?;
    if changed != 1 {
        return Err("remove protection first".into());
    }
    Ok(())
}
pub fn remove(dir: &Path, id: i64) -> Result<()> {
    let sql = if id < 0 {
        "DELETE FROM file_preferences WHERE -id=?"
    } else {
        "DELETE FROM cleanup_rules WHERE id=?"
    };
    if database(dir)?.execute(sql, [id])? != 1 {
        return Err("changed".into());
    }
    Ok(())
}
fn eligible(dir: &Path, path: &Path, rs: &[Rule], file: &File) -> Option<&'static str> {
    if blocked(path) || links(file).ok() != Some(1) {
        return None;
    }
    // A temp-file rule never authorizes cleaning a Git checkout. Only
    // inspect marker metadata, including linked worktrees and broken links.
    for parent in path.parent()?.ancestors() {
        match fs::symlink_metadata(parent.join(".git")) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            _ => return None,
        }
    }
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    if !matches!(
        ext.as_str(),
        "tmp" | "dmp" | "log" | "crdownload" | "part" | "incomplete" | "pyc"
    ) {
        return None;
    }
    let age = file
        .metadata()
        .ok()?
        .modified()
        .ok()?
        .elapsed()
        .ok()?
        .as_secs()
        / 86400;
    // Fresh temp/log files may only be reviewed for reversible isolation.
    // Incomplete downloads and dump files still require the full cooling period.
    if age < 14 && !matches!(ext.as_str(), "tmp" | "log" | "pyc") {
        return None;
    }
    let folded = PathBuf::from(path.to_str()?.to_lowercase());
    let mut allowed = std::env::var_os("LOCALAPPDATA")
        .and_then(|v| fs::canonicalize(PathBuf::from(v).join("Temp")).ok())
        .is_some_and(|p| folded.starts_with(p.to_string_lossy().to_lowercase()));
    for rule in rs {
        if folded.starts_with(&rule.path) {
            if rule.kind != "allow" {
                return None;
            }
            let root = path
                .ancestors()
                .find(|p| p.to_string_lossy().to_lowercase() == rule.path)?;
            if Grant::local(root, &[dir.to_owned()], false)
                .ok()?
                .scope()
                .ok()?
                != rule.identity
            {
                return None;
            }
            allowed = true
        }
    }
    allowed.then_some(if age < 14 {
        "recent"
    } else if ext == "tmp" && age >= 30 {
        "low"
    } else {
        "review"
    })
}
#[derive(Serialize, Clone)]
pub struct Candidate {
    pub entry: i64,
    pub relative: String,
    pub bytes: u64,
    pub allocated: Option<u64>,
    pub kind: &'static str,
    pub created_seconds: Option<u64>,
    pub idle_seconds: Option<u64>,
    #[serde(skip)]
    stamp: [u8; 32],
    #[serde(skip)]
    digest: [u8; 32],
}
#[derive(Serialize)]
pub struct TempPage {
    pub visited: u64,
    pub more: bool,
    pub skipped: Vec<(String, &'static str, Option<u64>)>,
}
pub struct Preview {
    cursor: Option<fs::ReadDir>,
    visited: u64,
    grant: Grant,
    id: i64,
    temp_at: Option<std::time::Instant>,
    rs: Vec<Rule>,
    pub rows: Vec<Candidate>,
}
fn relative_path(grant: &Grant, name: &str) -> Result<PathBuf> {
    if name.contains(['/', ':', '\0'])
        || name.split('\\').any(|s| {
            s.is_empty() || s.ends_with([' ', '.']) || private(s) || s.chars().any(char::is_control)
        })
    {
        return Err("unsafe name".into());
    }
    let p = grant.root.join(name);
    if !p.starts_with(&grant.root)
        || blocked(&p)
        || grant
            .excludes
            .iter()
            .any(|e| Path::new(&p.to_string_lossy().to_lowercase()).starts_with(e))
    {
        return Err("excluded".into());
    }
    Ok(p)
}
fn scope(dir: &Path, id: i64) -> Result<Vec<u8>> {
    Ok(control(dir)?.query_row("SELECT scope FROM baselines WHERE id=?", [id], |r| r.get(0))?)
}
fn temp_root() -> Result<PathBuf> {
    let path = crate::tools::package::profile()?.join(r"AppData\Local\Temp");
    if fs::canonicalize(&path)?
        != fs::canonicalize(
            PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or("profile")?).join("Temp"),
        )?
    {
        return Err("redirected temp".into());
    }
    Ok(path)
}

pub fn cache_permitted(dir: &Path, kind: super::cache::Kind) -> Result<bool> {
    let root = crate::tools::package::profile()?
        .join(r"AppData\Local")
        .join(kind.location());
    let path = PathBuf::from(fs::canonicalize(root)?.to_string_lossy().to_lowercase());
    Ok(!exclusions(dir)?
        .iter()
        .any(|p| path.starts_with(p) || p.starts_with(&path)))
}

impl Preview {
    pub fn temporary(dir: &Path) -> Result<Self> {
        Self::start_temp(dir, &temp_root()?)
    }
    fn start_temp(dir: &Path, root: &Path) -> Result<Self> {
        let grant = Grant::local(root, &[dir.to_owned()], true)?;
        let rs = rules(&database(dir)?)?;
        let cursor = Some(fs::read_dir(&grant.root)?);
        Ok(Self {
            grant,
            id: 0,
            temp_at: None,
            cursor,
            visited: 0,
            rs,
            rows: vec![],
        })
    }
    // Yield the directory cursor to the caller regularly, without truncating the scan.
    pub fn next_temp(&mut self, dir: &Path, live: impl Fn() -> bool) -> Result<TempPage> {
        self.grant.check_root()?;
        let cursor = self.cursor.as_mut().ok_or("no scan")?;
        let mut skipped = vec![];
        let start = std::time::Instant::now();
        for n in 0..512 {
            if n % 32 == 0 && !live() {
                return Err("cancelled".into());
            }
            if n > 0 && start.elapsed().as_millis() >= 120 {
                break;
            }
            let Some(item) = cursor.next() else {
                self.cursor = None;
                self.temp_at = Some(std::time::Instant::now());
                break;
            };
            self.visited += 1;
            let Ok(item) = item else {
                skipped.push((format!("目录项 #{}", self.visited), "unreadable", None));
                continue;
            };
            let Ok(relative) = item.file_name().into_string() else {
                skipped.push((format!("目录项 #{}", self.visited), "unreadable", None));
                continue;
            };
            let Ok(p) = relative_path(&self.grant, &relative) else {
                continue;
            };
            if !matches!(
                p.extension()
                    .and_then(|v| v.to_str())
                    .unwrap_or_default()
                    .to_ascii_lowercase()
                    .as_str(),
                "tmp" | "log" | "dmp" | "part" | "pyc" | "crdownload" | "incomplete"
            ) {
                continue;
            }
            if self.rs.iter().any(|r| {
                r.kind != "allow"
                    && Path::new(&p.to_string_lossy().to_lowercase()).starts_with(&r.path)
            }) {
                continue;
            }
            let metadata = item.metadata().ok();
            if metadata.as_ref().is_some_and(|m| !m.is_file()) {
                continue;
            }
            let f = match open(&p, false) {
                Ok(f) => f,
                Err(e) => {
                    let reason = match e.raw_os_error() {
                        Some(32 | 33) => "busy",
                        Some(5) => "denied",
                        Some(2 | 3) => "missing",
                        _ => "unreadable",
                    };
                    skipped.push((relative, reason, metadata.map(|m| m.len())));
                    continue;
                }
            };
            let (Ok(m), Ok(stamp)) = (f.metadata(), location_stamp(&f, &relative)) else {
                skipped.push((relative, "unreadable", metadata.map(|m| m.len())));
                continue;
            };
            let Some(kind) = eligible(dir, &p, &self.rs, &f) else {
                continue;
            };
            let seconds =
                |t: io::Result<std::time::SystemTime>| t.ok()?.elapsed().ok().map(|d| d.as_secs());
            self.rows.push(Candidate {
                entry: self.visited as i64,
                relative,
                bytes: m.len(),
                allocated: None,
                kind,
                stamp,
                digest: [0; 32],
                created_seconds: seconds(m.created()),
                idle_seconds: seconds(m.modified())
                    .zip(seconds(m.accessed()))
                    .map(|(a, b)| a.min(b)),
            });
        }
        Ok(TempPage {
            visited: self.visited,
            more: self.cursor.is_some(),
            skipped,
        })
    }
    pub fn inspect(dir: &Path, root: &Path, id: i64) -> Result<Self> {
        Self::inspect_scope(dir, root, id, None)
    }
    pub fn inspect_scope(
        dir: &Path,
        root: &Path,
        id: i64,
        scope_item: Option<(&str, bool)>,
    ) -> Result<Self> {
        let grant = Grant::local(root, &[dir.to_owned()], true)?;
        if grant.scope()? != scope(dir, id)? {
            return Err("wrong root".into());
        }
        let rs = rules(&database(dir)?)?;
        let rows = crate::store::published(dir, id, |tx| {
            // Restrict before sorting and before the 200-candidate cap.
            let (exact, prefix) = match scope_item {
                Some((path, true)) => (None, Some(format!("{path}\\"))),
                Some((path, false)) => (Some(path), None),
                None => (None, None),
            };
            let mut s = tx.prepare(
                "SELECT e.rowid,e.path,e.bytes,l.stamp,e.digest,e.allocated
                 FROM entries e JOIN locations l ON l.run=e.run AND l.entry=e.rowid
                 WHERE e.run=?1 AND length(e.digest)=32 AND l.advice!='protect'
                 AND (?2 IS NULL OR e.path=?2) AND (?3 IS NULL OR instr(e.path,?3)=1)
                 ORDER BY e.allocated DESC,e.path",
            )?;
            let mut cursor = s.query(rusqlite::params![id, exact, prefix])?;
            let mut rows = Vec::new();
            while let Some(r) = cursor.next()? {
                let relative: String = r.get(1)?;
                let Ok(p) = relative_path(&grant, &relative) else {
                    continue;
                };
                let Ok(_pins) = local_directory(p.parent().ok_or("parent")?) else {
                    continue;
                };
                let Ok(f) = open(&p, false) else { continue };
                let Some(kind) = eligible(dir, &p, &rs, &f) else {
                    continue;
                };
                let stamp = r.get::<_, [u8; 32]>(3)?;
                if location_stamp(&f, &relative)? == stamp {
                    let metadata = f.metadata()?;
                    let seconds = |t: std::io::Result<std::time::SystemTime>| {
                        t.ok()?.elapsed().ok().map(|d| d.as_secs())
                    };
                    let modified = seconds(metadata.modified());
                    let accessed = seconds(metadata.accessed());
                    rows.push(Candidate {
                        created_seconds: seconds(metadata.created()),
                        idle_seconds: modified.zip(accessed).map(|(a, b)| a.min(b)),
                        entry: r.get(0)?,
                        relative,
                        bytes: r.get(2)?,
                        allocated: r.get(5)?,
                        kind,
                        stamp,
                        digest: r.get(4)?,
                    });
                }
                if rows.len() == 200 {
                    break;
                }
            }
            Ok(rows)
        })?;
        Ok(Self {
            grant,
            id,
            temp_at: None,
            cursor: None,
            visited: 0,
            rs,
            rows,
        })
    }
    pub fn root(&self) -> &Path {
        &self.grant.root
    }
    pub fn selected_files(&self, ids: &[i64], permanent: bool) -> Option<Vec<&Candidate>> {
        if self.cursor.is_some() || ids.is_empty() || ids.len() > self.rows.len() {
            return None;
        }
        let mut by_id = self
            .rows
            .iter()
            .map(|r| (r.entry, r))
            .collect::<std::collections::HashMap<_, _>>();
        ids.iter()
            .map(|id| by_id.remove(id).filter(|r| !permanent || r.kind == "low"))
            .collect()
    }
    pub fn cancel(&self, dir: &Path, row: &Candidate) -> Result<()> {
        cancelled(dir, format!("{}-{}", self.id, row.entry), "hold")
    }
    pub fn apply(&self, dir: &Path, image: &Image, row: &Candidate) -> Result<i64> {
        self.apply_batch(dir, image, row, std::time::Instant::now())
    }
    // Expiry applies to the confirmation, not the time spent processing earlier rows.
    pub fn apply_batch(
        &self,
        dir: &Path,
        image: &Image,
        row: &Candidate,
        confirmed: std::time::Instant,
    ) -> Result<i64> {
        tracked(dir, format!("{}-{}", self.id, row.entry), "hold", |op| {
            self.move_one(dir, image, row, op, confirmed)
        })
    }
    fn move_one(
        &self,
        dir: &Path,
        image: &Image,
        row: &Candidate,
        op: i64,
        confirmed: std::time::Instant,
    ) -> Result<i64> {
        if self.cursor.is_some() {
            return Err("scan in progress".into());
        }
        self.grant.check_root()?;
        let p = relative_path(&self.grant, &row.relative)?;
        let parent = p.parent().ok_or("parent")?;
        let _pins = local_directory(parent)?;
        crate::coordinator::Ledger::require_idle(dir, &_pins)?;
        let c = database(dir)?;
        if rules(&c)? != self.rs {
            return Err("rules changed".into());
        }
        if let Some(at) = self.temp_at {
            if confirmed
                .checked_duration_since(at)
                .is_none_or(|age| age.as_secs() >= 300)
                || self.grant.root != fs::canonicalize(temp_root()?)?
                || row.relative.contains('\\')
            {
                return Err("expired temp selection".into());
            }
        } else {
            crate::store::published(dir, self.id, |_| Ok(()))?;
        }
        let mut checked = row.clone();
        if self.temp_at.is_some() {
            let source = open(&p, false)?;
            if location_stamp(&source, &row.relative)? != row.stamp {
                return Err("changed".into());
            }
            let mut worker = Worker::spawn(&image.path, image.digest, |_| Ok(()))?;
            checked.digest = worker
                .inspect(
                    Request {
                        job: 1,
                        sequence: 1,
                        hash: true,
                    },
                    &source,
                    || true,
                )?
                .digest
                .ok_or("digest")?;
        }
        let row = &checked;
        let f = verified(image, &p, &row.relative, row.stamp, row.digest)?;
        if eligible(dir, &p, &self.rs, &f) != Some(row.kind) {
            return Err("not eligible".into());
        }
        isolate(&self.grant, &c, parent, &f, row, op)
    }
}
fn isolate(
    grant: &Grant,
    c: &Connection,
    parent: &Path,
    f: &File,
    row: &Candidate,
    op: i64,
) -> Result<i64> {
    let folder = parent.join(".wumode-vault-hold");
    if !folder.try_exists()? {
        fs::create_dir(&folder)?
    }
    let _pins2 = local_directory(&folder)?;
    let token: String = c.query_row("SELECT lower(hex(randomblob(16)))", [], |r| r.get(0))?;
    let dst = folder.join(format!("{token}.hold"));
    let tx = c.unchecked_transaction()?;
    tx.execute("INSERT INTO local_holds(scope,relative,stamp,digest,bytes,token,phase) VALUES(?,?,?,?,?,?,'pending')",params![grant.scope()?,row.relative,row.stamp,row.digest,row.bytes,token])?;
    let id = tx.last_insert_rowid();
    tx.execute("INSERT INTO cleanup_links VALUES(?,?)", params![op, id])?;
    tx.commit()?;
    grant.check_root()?;
    #[cfg(test)]
    interruption(1);
    rename(f, &dst)?;
    #[cfg(test)]
    interruption(2);
    c.execute("UPDATE local_holds SET phase='held' WHERE id=?", [id])?;
    Ok(id)
}
fn verified(
    image: &Image,
    path: &Path,
    name: &str,
    stamp: [u8; 32],
    digest: [u8; 32],
) -> Result<File> {
    let f = File::options()
        .access_mode(FILE_GENERIC_READ | DELETE)
        .share_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    if f.metadata()?.file_attributes() & (FILE_ATTRIBUTE_REPARSE_POINT | BLOCK) != 0
        || links(&f)? != 1
        || location_stamp(&f, name)? != stamp
    {
        return Err("changed".into());
    }
    let mut worker = Worker::spawn(&image.path, image.digest, |_| Ok(()))?;
    let result = worker.inspect(
        Request {
            job: 1,
            sequence: 1,
            hash: true,
        },
        &f,
        || true,
    )?;
    if result.digest != Some(digest) {
        return Err("content changed".into());
    }
    Ok(f)
}
pub(crate) fn rename(f: &File, dst: &Path) -> Result<()> {
    let name: Vec<u16> = dst.as_os_str().encode_wide().collect();
    let bytes = std::mem::size_of_val(name.as_slice());
    let len = std::mem::size_of::<FILE_RENAME_INFO>() + bytes;
    // An aligned, zeroed variable-length record leaves ReplaceIfExists false.
    let mut data = vec![0usize; len.div_ceil(std::mem::size_of::<usize>())];
    let info = data.as_mut_ptr().cast::<FILE_RENAME_INFO>();
    unsafe {
        (*info).FileNameLength = bytes.try_into()?;
        std::ptr::copy_nonoverlapping(
            name.as_ptr(),
            std::ptr::addr_of_mut!((*info).FileName).cast(),
            name.len(),
        );
        if SetFileInformationByHandle(
            f.as_raw_handle(),
            FileRenameInfo,
            info.cast(),
            len.try_into()?,
        ) == 0
        {
            return Err(io::Error::last_os_error().into());
        }
    }
    Ok(())
}
/// Check location only. Restoration separately verifies identity and content.
pub fn present(dir: &Path, root: &Path, id: i64) -> Result<bool> {
    let grant = Grant::local(root, &[dir.to_owned()], true)?;
    let (name, token): (String,String) = database(dir)?.query_row(
        "SELECT relative,token FROM local_holds WHERE id=? AND scope=? AND phase IN ('pending','held','returning','purging')",
        params![id, grant.scope()?], |r| Ok((r.get(0)?,r.get(1)?)))?;
    if token.len() != 32 || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("bad locator".into());
    }
    let path = leftovers::recovery_path(&grant, &name)?;
    let parent = path.parent().ok_or("parent")?;
    let _pins = local_directory(parent)?;
    let folder = crate::names::vault_hold_for_token(parent, &token);
    let found = if folder.try_exists()? {
        let _hold = local_directory(&folder)?;
        match open(&folder.join(format!("{token}.hold")), false) {
            Ok(f) if f.metadata()?.is_file() => true,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
            _ => return Err("unavailable".into()),
        }
    } else {
        false
    };
    grant.check_root()?;
    Ok(found)
}

pub fn restore(dir: &Path, root: &Path, id: i64, image: &Image) -> Result<()> {
    audited(dir, format!("#{id}"), "restore", || {
        restore_one(dir, root, id, image)
    })
}
fn restore_one(dir: &Path, root: &Path, id: i64, image: &Image) -> Result<()> {
    let grant = Grant::local(root, &[dir.to_owned()], true)?;
    let c = database(dir)?;
    let (name,stamp,digest,token):(String,[u8;32],[u8;32],String)=c.query_row("SELECT relative,stamp,digest,token FROM local_holds WHERE id=? AND scope=? AND phase IN ('pending','held','returning','purging')",params![id,grant.scope()?],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)))?;
    if token.len() != 32 || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("bad locator".into());
    }
    let p = leftovers::recovery_path(&grant, &name)?;
    let folder = crate::names::vault_hold_for_token(p.parent().ok_or("no parent")?, &token);
    let _pins = local_directory(&folder)?;
    crate::coordinator::Ledger::require_idle(dir, &_pins)?;
    let src = folder.join(format!("{token}.hold"));
    if src.try_exists()? {
        let f = verified(image, &src, &name, stamp, digest)?;
        if p.try_exists()? {
            return Err("occupied".into());
        }
        c.execute("UPDATE local_holds SET phase='returning' WHERE id=?", [id])?;
        grant.check_root()?;
        #[cfg(test)]
        interruption(3);
        rename(&f, &p)?;
        #[cfg(test)]
        interruption(4);
    } else {
        let _f = verified(image, &p, &name, stamp, digest)?;
    }
    c.execute("UPDATE local_holds SET phase='restored' WHERE id=?", [id])?;
    Ok(())
}
#[cfg(test)]
fn interruption(point: u8) {
    if crate::names::env_var("WUMODE_CLEANUP_FAULT", "WITCHUP_CLEANUP_FAULT")
        .ok()
        .and_then(|v| v.parse::<u8>().ok())
        == Some(point)
    {
        std::process::exit(60 + i32::from(point));
    }
}

#[cfg(test)]
mod recovery_tests {
    use super::*;
    pub(super) fn worker() -> Result<Image> {
        use sha2::{Digest, Sha256};
        let path = std::env::current_exe()?
            .ancestors()
            .find(|p| p.ends_with("debug") || p.ends_with("release"))
            .ok_or("profile")?
            .join("WuMode-File-Worker.exe");
        Ok(Image {
            digest: Sha256::digest(fs::read(&path)?).into(),
            path,
        })
    }
    #[test]
    fn space_preview_limits_candidates_to_exact_file_or_subtree() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().join("files");
        let db = tmp.path().join("state");
        fs::create_dir(&db)?;
        for name in ["A", "A2"] {
            fs::create_dir_all(root.join(name))?;
            let path = root.join(name).join("sample.tmp");
            fs::write(&path, b"known")?;
            File::options().write(true).open(path)?.set_modified(
                std::time::SystemTime::now() - std::time::Duration::from_secs(31 * 86400),
            )?;
        }
        add(&db, &root, "allow")?;
        let grant = Grant::local(&root, std::slice::from_ref(&db), true)?;
        let run = crate::scan(&db, &worker()?, &grant, |_| {})?;
        let all = Preview::inspect(&db, &root, run.id)?;
        assert_eq!(all.rows.len(), 2);
        for scope in [("A",true),(r"A\sample.tmp",false)] {
            let one = Preview::inspect_scope(&db, &root, run.id, Some(scope))?;
            assert_eq!(one.rows.len(), 1);
            assert_eq!(one.rows[0].relative, r"A\sample.tmp");
            let other = all.rows.iter().find(|r| r.relative.starts_with("A2")).unwrap();
            assert!(one.selected_files(&[other.entry], false).is_none());
        }
        assert!(records(&db)?.holds.is_empty());
        Ok(())
    }
    #[test]
    #[ignore = "child of six_interruption_boundaries"]
    fn stopped_host() -> Result<()> {
        let dir = std::env::current_dir()?;
        let root = dir.join("files");
        let db = dir.join("state");
        if crate::names::env_var_os("WUMODE_CLEANUP_FAULT", "WITCHUP_CLEANUP_FAULT").is_none() {
            return Err("missing test scope".into());
        }
        fs::create_dir(&root)?;
        fs::create_dir(&db)?;
        let path = root.join("sample.tmp");
        fs::write(&path, b"known")?;
        File::options().write(true).open(path)?.set_modified(
            std::time::SystemTime::now() - std::time::Duration::from_secs(31 * 86400),
        )?;
        let image = worker()?;
        add(&db, &root, "allow")?;
        let grant = Grant::local(&root, std::slice::from_ref(&db), true)?;
        let run = crate::scan(&db, &image, &grant, |_| {})?;
        let preview = Preview::inspect(&db, &root, run.id)?;
        let id = preview.apply(&db, &image, &preview.rows[0])?;
        if matches!(
            crate::names::env_var("WUMODE_CLEANUP_FAULT", "WITCHUP_CLEANUP_FAULT").as_deref(),
            Ok("5" | "6")
        ) {
            Disposal::review(&db, &root, id, Mode::Held)?.confirmed(&image, || true)?;
        } else {
            restore(&db, &root, id, &image)?;
        }
        Err("fault missed".into())
    }
    #[test]
    fn six_interruption_boundaries() -> Result<()> {
        let image = worker()?;
        for point in 1..=6 {
            let scope = tempfile::tempdir()?;
            let dir = scope.path().join("state");
            let root = scope.path().join("files");
            let path = root.join("sample.tmp");
            let status = std::process::Command::new(std::env::current_exe()?)
                .args([
                    "--ignored",
                    "--exact",
                    "scan::cleanup::recovery_tests::stopped_host",
                ])
                .current_dir(scope.path())
                .env_remove("DEEPSEEK_API_KEY")
                .env("WUMODE_CLEANUP_FAULT", point.to_string())
                .status()?;
            assert_eq!(status.code(), Some(60 + point));
            crate::recover(&dir)?;
            let list = records(&dir)?;
            assert_eq!(list.holds.len(), 1);
            assert_eq!(list.audit[0].outcome, "unconfirmed");
            let held = &list.holds[0];
            let first = list.audit.last().unwrap().id;
            let evidence = operation(&dir, first)?;
            assert_eq!(evidence.hold, Some(held.id));
            assert_eq!(evidence.phase.as_ref(), Some(&held.phase));
            assert!(operation(&dir, i64::MAX).is_err());
            if point >= 5 {
                assert_eq!(held.phase, "purging");
                assert!(Disposal::review(&dir, &root, held.id, Mode::Held).is_err());
                assert_eq!(present(&dir, &root, held.id)?, point == 5);
                if point == 6 {
                    assert!(restore(&dir, &root, held.id, &image).is_err());
                    assert!(!path.exists());
                    assert_eq!(records(&dir)?.holds[0].phase, "purging");
                    continue;
                }
            } else {
                assert_eq!(held.phase, if point <= 2 { "pending" } else { "returning" });
            }
            assert_eq!(records(&dir)?.rules.len(), 1);
            let moved = matches!(point, 2 | 3 | 5);
            assert_eq!(present(&dir, &root, held.id)?, moved);
            assert_eq!(path.exists(), !moved);
            if moved {
                fs::write(&path, b"collision")?;
                assert!(restore(&dir, &root, held.id, &image).is_err());
                assert_eq!(fs::read(&path)?, b"collision");
                fs::remove_file(&path)?;
            }
            restore(&dir, &root, held.id, &image)?;
            crate::recover(&dir)?;
            let after = records(&dir)?;
            assert!(after.holds.is_empty());
            assert_eq!(operation(&dir, first)?.phase.as_deref(), Some("restored"));
            assert_eq!(operation(&dir, after.audit[0].id)?.hold, Some(held.id));
            assert_eq!(after.audit[0].outcome, "verified");
            assert!(!serde_json::to_string(&after.audit)?.contains("sample.tmp"));
            assert!(restore(&dir, &root, held.id, &image).is_err());
            assert_eq!(fs::read(path)?, b"known");
            assert_eq!(fs::read_dir(root.join(".wumode-vault-hold"))?.count(), 0);
        }
        Ok(())
    }
}

#[test]
fn temporary_cursor_ignores_old_limits() -> Result<()> {
    use std::os::windows::fs::OpenOptionsExt;
    let root = tempfile::tempdir()?;
    let state = tempfile::tempdir()?;
    let dir = state.path();
    add(dir, root.path(), "allow")?;
    for i in 0..10001 {
        File::create(root.path().join(format!("{i}.txt")))?;
    }
    for i in 0..525 {
        File::create(root.path().join(format!("{i}.tmp")))?;
    }
    File::create(root.path().join("huge.log"))?.set_len(300 * 1024 * 1024)?;
    let _locked = File::options()
        .write(true)
        .create_new(true)
        .share_mode(0)
        .open(root.path().join("locked.tmp"))?;
    let mut p = Preview::start_temp(dir, root.path())?;
    assert!(p.next_temp(dir, || false).is_err());
    let mut pages = 0;
    let mut skipped = vec![];
    loop {
        let page = p.next_temp(dir, || true)?;
        pages += 1;
        skipped.extend(page.skipped);
        if !page.more {
            break;
        }
    }
    assert!(pages > 20);
    assert_eq!(p.visited, 10528);
    assert_eq!(p.rows.len(), 526);
    let ids = p
        .rows
        .iter()
        .take(355)
        .map(|row| row.entry)
        .collect::<Vec<_>>();
    assert_eq!(p.selected_files(&ids, false).unwrap().len(), 355);
    assert!(p.selected_files(&ids, true).is_none());
    assert!(p.selected_files(&[ids[0], ids[0]], false).is_none());
    assert!(p.selected_files(&[-1], false).is_none());
    assert_eq!(
        p.rows.iter().map(|r| r.bytes).sum::<u64>(),
        300 * 1024 * 1024
    );
    assert!(
        skipped
            .iter()
            .any(|(name, reason, _)| name == "locked.tmp" && *reason == "busy")
    );
    Ok(())
}
