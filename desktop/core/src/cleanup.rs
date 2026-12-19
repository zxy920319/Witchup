//! User-selected, content-verified moves. No purge operation.
use super::*;
use rusqlite::Connection;
use serde::Serialize;
use std::os::windows::ffi::OsStrExt;

fn database(dir: &Path) -> Result<Connection> {
    let c = control(dir)?;
    c.execute_batch("CREATE TABLE IF NOT EXISTS cleanup_rules(
      id INTEGER PRIMARY KEY AUTOINCREMENT,path TEXT UNIQUE,kind TEXT NOT NULL,identity BLOB NOT NULL);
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
pub struct Records {
    pub rules: Vec<Rule>,
    pub holds: Vec<Held>,
}
fn rules(c: &Connection) -> Result<Vec<Rule>> {
    Ok(
        c.prepare("SELECT id,path,kind,identity FROM cleanup_rules ORDER BY path")?
            .query_map([], |r| {
                Ok(Rule {
                    id: r.get(0)?,
                    path: r.get(1)?,
                    kind: r.get(2)?,
                    identity: r.get(3)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?,
    )
}
pub fn records(dir: &Path) -> Result<Records> {
    let c = database(dir)?;
    let holds=c.prepare("SELECT id,relative,bytes,phase,at FROM local_holds WHERE phase!='restored' ORDER BY id DESC")?.query_map([],|r|Ok(Held{id:r.get(0)?,relative:r.get(1)?,bytes:r.get(2)?,phase:r.get(3)?,at:r.get(4)?}))?.collect::<rusqlite::Result<_>>()?;
    Ok(Records {
        rules: rules(&c)?,
        holds,
    })
}
fn blocked(p: &Path) -> bool {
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
    if database(dir)?.execute("DELETE FROM cleanup_rules WHERE id=?", [id])? != 1 {
        return Err("changed".into());
    }
    Ok(())
}
fn eligible(dir: &Path, path: &Path, rs: &[Rule], file: &File) -> Option<&'static str> {
    if blocked(path) || links(file).ok() != Some(1) {
        return None;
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
    if age < 14 {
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
    allowed.then_some(if ext == "tmp" && age >= 30 {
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
    pub kind: &'static str,
    #[serde(skip)]
    stamp: [u8; 32],
    #[serde(skip)]
    digest: [u8; 32],
}
pub struct Preview {
    grant: Grant,
    id: i64,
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
impl Preview {
    pub fn inspect(dir: &Path, root: &Path, id: i64) -> Result<Self> {
        let grant = Grant::local(root, &[dir.to_owned()], true)?;
        if grant.scope()? != scope(dir, id)? {
            return Err("wrong root".into());
        }
        let rs = rules(&database(dir)?)?;
        let rows = crate::store::published(dir, id, |tx| {
            let mut s=tx.prepare("SELECT e.rowid,e.path,e.bytes,l.stamp,e.digest FROM entries e JOIN locations l ON l.run=e.run AND l.entry=e.rowid WHERE e.run=? AND length(e.digest)=32 AND l.advice!='protect' ORDER BY e.allocated DESC,e.path")?;
            let mut cursor = s.query([id])?;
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
                    rows.push(Candidate {
                        entry: r.get(0)?,
                        relative,
                        bytes: r.get(2)?,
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
            rs,
            rows,
        })
    }
    pub fn apply(&self, dir: &Path, image: &Image, row: &Candidate) -> Result<i64> {
        self.grant.check_root()?;
        let p = relative_path(&self.grant, &row.relative)?;
        let parent = p.parent().ok_or("parent")?;
        let _pins = local_directory(parent)?;
        let c = database(dir)?;
        if rules(&c)? != self.rs {
            return Err("rules changed".into());
        }
        crate::store::published(dir, self.id, |_| Ok(()))?;
        let f = verified(image, &p, &row.relative, row.stamp, row.digest)?;
        if eligible(dir, &p, &self.rs, &f) != Some(row.kind) {
            return Err("not eligible".into());
        }
        let folder = parent.join(".witchup-vault-hold");
        if !folder.try_exists()? {
            fs::create_dir(&folder)?
        }
        let _pins2 = local_directory(&folder)?;
        let token: String = c.query_row("SELECT lower(hex(randomblob(16)))", [], |r| r.get(0))?;
        let dst = folder.join(format!("{token}.hold"));
        c.execute("INSERT INTO local_holds(scope,relative,stamp,digest,bytes,token,phase) VALUES(?,?,?,?,?,?,'pending')",params![self.grant.scope()?,row.relative,row.stamp,row.digest,row.bytes,token])?;
        let id = c.last_insert_rowid();
        self.grant.check_root()?;
        rename(&f, &dst)?;
        c.execute("UPDATE local_holds SET phase='held' WHERE id=?", [id])?;
        Ok(id)
    }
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
fn rename(f: &File, dst: &Path) -> Result<()> {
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
        "SELECT relative,token FROM local_holds WHERE id=? AND scope=? AND phase IN ('pending','held','returning')",
        params![id, grant.scope()?], |r| Ok((r.get(0)?,r.get(1)?)))?;
    if token.len() != 32 || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("bad locator".into());
    }
    let path = relative_path(&grant, &name)?;
    let parent = path.parent().ok_or("parent")?;
    let _pins = local_directory(parent)?;
    let folder = parent.join(".witchup-vault-hold");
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
    let grant = Grant::local(root, &[dir.to_owned()], true)?;
    let c = database(dir)?;
    let (name,stamp,digest,token):(String,[u8;32],[u8;32],String)=c.query_row("SELECT relative,stamp,digest,token FROM local_holds WHERE id=? AND scope=? AND phase IN ('pending','held','returning')",params![id,grant.scope()?],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)))?;
    if token.len() != 32 || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("bad locator".into());
    }
    let p = relative_path(&grant, &name)?;
    let folder = p.parent().ok_or("no parent")?.join(".witchup-vault-hold");
    let _pins = local_directory(&folder)?;
    let src = folder.join(format!("{token}.hold"));
    if src.try_exists()? {
        let f = verified(image, &src, &name, stamp, digest)?;
        if p.try_exists()? {
            return Err("occupied".into());
        }
        c.execute("UPDATE local_holds SET phase='returning' WHERE id=?", [id])?;
        grant.check_root()?;
        rename(&f, &p)?;
    } else {
        let _f = verified(image, &p, &name, stamp, digest)?;
    }
    c.execute("UPDATE local_holds SET phase='restored' WHERE id=?", [id])?;
    Ok(())
}
