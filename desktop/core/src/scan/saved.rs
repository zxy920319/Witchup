//! Remember a selection, never an authorization. No path is touched on list.
use super::*;
pub mod disks;

/// Bound local storage and native confirmations independently of worker batches.
pub const MAX_CHOICES: usize = 512;
use crate::coordinator::local_data;
use rusqlite::Connection;

#[derive(serde::Serialize)]
pub struct Choice {
    pub id: [u8; 16],
    pub label: Option<String>,
    pub category: Option<String>,
}
#[derive(serde::Serialize, serde::Deserialize)]
struct Record {
    path: PathBuf,
    scope: Vec<u8>,
    #[serde(default)]
    category: Option<String>,
}
fn db(dir: &Path) -> Result<Connection> {
    let c = control(dir)?;
    c.execute_batch(
        "CREATE TABLE IF NOT EXISTS scan_choices(
        id BLOB PRIMARY KEY NOT NULL CHECK(length(id)=16),
        sealed BLOB NOT NULL CHECK(length(sealed) BETWEEN 1 AND 131072))",
    )?;
    Ok(c)
}
fn entropy(id: [u8; 16]) -> [u8; 32] {
    Sha256::new()
        .chain_update(b"witchup-scan-choice-v1")
        .chain_update(id)
        .finalize()
        .into()
}
fn decode(id: [u8; 16], bytes: &[u8]) -> Result<Record> {
    let item: Record = serde_json::from_slice(&local_data(entropy(id), bytes, false)?)?;
    if item.scope.len() != 32 || !item.path.is_absolute() {
        return Err("invalid choice".into());
    }
    label(&item.path)?;
    Ok(item)
}
fn label(path: &Path) -> Result<String> {
    let s = path.to_str().ok_or("unsupported path")?;
    if s.chars()
        .any(|c| c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
        || s.encode_utf16().count() > 1400
    {
        return Err("ambiguous path".into());
    }
    Ok(s.strip_prefix(r"\\?\").unwrap_or(s).to_owned())
}
fn rows(db: &Connection) -> Result<Vec<Choice>> {
    let mut q = db.prepare("SELECT id,sealed FROM scan_choices ORDER BY rowid LIMIT ?")?;
    let choices = q
        .query_map([MAX_CHOICES + 1], |row| {
            let id = row.get(0)?;
            let sealed: Vec<u8> = row.get(1)?;
            let item = decode(id, &sealed).ok();
            Ok(Choice {
                id,
                label: item.as_ref().and_then(|r| label(&r.path).ok()),
                category: item.and_then(|r| r.category),
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if choices.len() > MAX_CHOICES {
        return Err("too many choices".into());
    }
    Ok(choices)
}
pub fn list(dir: &Path) -> Result<Vec<Choice>> {
    rows(&db(dir)?)
}

/// Called only after the native picker and a separate save confirmation.
pub fn remember(dir: &Path, chosen: &Path) -> Result<[u8; 16]> {
    remember_all(dir, &[chosen.to_owned()]).map(|ids| ids[0])
}

/// One transaction, no restored grants or patrol permissions.
pub fn remember_all(dir: &Path, paths: &[PathBuf]) -> Result<Vec<[u8; 16]>> {
    remember_typed(dir, paths, &[])
}

pub fn remember_typed(dir: &Path, paths: &[PathBuf], categories: &[&str]) -> Result<Vec<[u8; 16]>> {
    if !categories.is_empty() && categories.len() != paths.len() {
        return Err("invalid categories".into());
    }
    if paths.is_empty() || paths.len() > MAX_CHOICES {
        return Err("selection limit".into());
    }
    let mut conn = db(dir)?;
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let mut ids = Vec::new();
    let mut existing = rows(&tx)?;
    for (i, path) in paths.iter().enumerate() {
        ids.push(insert_choice(dir, path, &tx, &mut existing, categories.get(i).copied())?);
    }
    tx.commit()?;
    Ok(ids)
}
fn insert_choice(dir: &Path, chosen: &Path, tx: &Connection, existing: &mut Vec<Choice>, category: Option<&str>) -> Result<[u8; 16]> {
    let grant = skill_roots::grant(dir,chosen,false)?;
    let display = label(&grant.root)?;
    let record = Record {
        path: grant.root.clone(),
        scope: grant.scope()?,
        category: match std::fs::symlink_metadata(grant.root.join(".git")) {
            _ if chosen.file_name().is_some_and(|s|s.eq_ignore_ascii_case("skills")) => Some("Skills 目录".into()),
            Ok(m) if m.is_dir() => Some("Git 仓库".into()),
            Ok(m) if m.is_file() => Some("Git 工作树或子模块".into()),
            _ => category.filter(|s| !s.is_empty()).map(str::to_owned),
        },
    };
    if let Some(old) = existing.iter().find(|r| {
        r.label
            .as_deref()
            .is_some_and(|s| s.eq_ignore_ascii_case(&display))
    }) {
        let sealed: Vec<u8> = tx.query_row(
            "SELECT sealed FROM scan_choices WHERE id=?",
            [old.id],
            |r| r.get(0),
        )?;
        if decode(old.id, &sealed)?.scope != record.scope {
            return Err("replaced choice".into());
        }
        return Ok(old.id);
    }
    if existing.len() >= MAX_CHOICES {
        return Err("selection limit".into());
    }
    let id: [u8; 16] = tx.query_row("SELECT randomblob(16)", [], |r| r.get(0))?;
    let sealed = local_data(entropy(id), &serde_json::to_vec(&record)?, true)?;
    grant.check_root()?;
    tx.execute(
        "INSERT INTO scan_choices(id,sealed) VALUES(?,?)",
        params![id, sealed],
    )?;
    existing.push(Choice { id, label: Some(display), category: record.category });
    Ok(id)
}

pub(crate) fn saved_scope(dir:&Path,id:[u8;16])->Result<Vec<u8>> {
    let sealed:Vec<u8>=db(dir)?.query_row("SELECT sealed FROM scan_choices WHERE id=?",[id],|row|row.get(0))?;
    Ok(decode(id,&sealed)?.scope)
}

/// Resolve a directory the native picker already remembered. This is only an
/// input to fixed operations; the recorded choice grants no access by itself.
pub fn path(dir: &Path, id: [u8; 16]) -> Result<PathBuf> {
    let sealed: Vec<u8> = db(dir)?
        .query_row("SELECT sealed FROM scan_choices WHERE id=?", [id], |row| {
            row.get(0)
        })?;
    Ok(decode(id, &sealed)?.path)
}

pub fn forget(dir: &Path, id: [u8; 16]) -> Result<()> {
    if db(dir)?.execute("DELETE FROM scan_choices WHERE id=?", [id])? != 1 {
        return Err("unknown choice".into());
    }
    Ok(())
}
pub fn authorize(
    dir: &Path,
    id: [u8; 16],
    hash: bool,
    confirm: impl FnOnce(&str) -> bool,
) -> Result<Grant> {
    let conn = db(dir)?;
    let sealed: Vec<u8> =
        conn.query_row("SELECT sealed FROM scan_choices WHERE id=?", [id], |row| {
            row.get(0)
        })?;
    let item = decode(id, &sealed)?;
    if !confirm(&label(&item.path)?) {
        return Err("not confirmed".into());
    }
    let current = || -> Result<bool> {
        Ok(conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM scan_choices WHERE id=? AND sealed=?)",
            params![id, sealed],
            |row| row.get(0),
        )?)
    };
    if !current()? {
        return Err("removed choice".into());
    }
    let grant = skill_roots::grant(dir,&item.path,hash)?;
    if grant.root != item.path || grant.scope()? != item.scope || !current()? {
        grant.revoke();
        return Err("root changed".into());
    }
    Ok(grant)
}

/// Confirm each stored identity before starting any work. No implicit
/// authorization for descendants, duplicates or unavailable choices.
pub fn batch(
    dir: &Path,
    ids: &[[u8; 16]],
    hash: bool,
    mut confirm: impl FnMut(&str) -> bool,
) -> Result<Vec<Grant>> {
    if !(1..=MAX_CHOICES).contains(&ids.len()) || ids.iter().enumerate().any(|(i, id)| ids[..i].contains(id))
    {
        return Err("invalid selection".into());
    }
    let mut selected: Vec<Grant> = Vec::new();
    for &id in ids {
        let grant = authorize(dir, id, hash, &mut confirm)?;
        if selected
            .iter()
            .any(|g| g.root.starts_with(&grant.root) || grant.root.starts_with(&g.root))
        {
            return Err("overlapping roots".into());
        }
        selected.push(grant);
    }
    let choices = list(dir)?;
    for (id, g) in ids.iter().zip(&selected) {
        g.check_root()?;
        if !choices.iter().any(|c| c.id == *id && c.label.is_some()) {
            return Err("removed choice".into());
        }
    }
    Ok(selected)
}

/// Read-only model listings for the current batch. This capability is never
/// serialized and has no path or action handle that can be supplied by a caller.
#[derive(Clone)]
pub struct ModelList {
    run: i64,
    files: u64,
    bytes: u64,
    scope: Vec<u8>,
}
#[derive(serde::Serialize)]
pub struct ModelRow {
    pub path: String,
    pub bytes: u64,
    pub precision: Option<String>,
}
impl ModelList {
    pub fn capture(dir: &Path, grant: &Grant, summary: &Summary) -> Result<Self> {
        grant.check_root()?;
        let scope = grant.scope()?;
        if !control(dir)?.query_row("SELECT EXISTS(SELECT 1 FROM scans JOIN baselines USING(id) JOIN scan_policy USING(id) WHERE id=? AND scope=? AND policy=3 AND status IN ('complete','partial') AND files=? AND bytes=?)",params![summary.id,scope,summary.files,summary.bytes],|r|r.get::<_,bool>(0))?{
           return Err("unavailable inventory".into())
        }
        Ok(Self {
            run: summary.id,
            files: summary.files,
            bytes: summary.bytes,
            scope,
        })
    }
    pub fn page(&self, dir: &Path, offset: u32) -> Result<Vec<ModelRow>> {
        let mut db = inventory(dir)?;
        let tx = db.transaction()?;
        if !control(dir)?.query_row(
            "SELECT EXISTS(SELECT 1 FROM baselines WHERE id=? AND scope=?)",
            params![self.run, self.scope],
            |r| r.get::<_, bool>(0),
        )? || !tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM checkpoint WHERE run=? AND files=? AND bytes=?)",
            params![self.run, self.files, self.bytes],
            |r| r.get::<_, bool>(0),
        )? {
            return Err("expired inventory".into());
        }
        let mut query=tx.prepare("SELECT path,bytes,category FROM entries WHERE run=? AND category IN ('model','model_partial','model_disabled','model_blob') ORDER BY bytes DESC,path LIMIT 51 OFFSET ?")?;
        Ok(query
            .query_map(params![self.run, offset], |r| {
                let path: String = r.get(0)?;
                Ok(ModelRow {
                    precision: crate::models::precision(&path, &r.get::<_, String>(2)?),
                    path,
                    bytes: r.get(1)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn large_workspace_preserves_types_and_validates_every_root() -> Result<()> {
        let state = tempfile::tempdir()?;
        let root = tempfile::tempdir()?;
        let paths: Vec<_> = (0..40).map(|i| root.path().join(i.to_string())).collect();
        for p in &paths { std::fs::create_dir_all(p.join(".git"))?; }
        let ids = remember_all(state.path(), &paths)?;
        assert_eq!(list(state.path())?.len(), 40);
        assert!(list(state.path())?.iter().all(|c| c.category.as_deref() == Some("Git 仓库")));
        let mut count = 0;
        assert!(batch(state.path(), &ids, false, |_| { count += 1; count < 35 }).is_err());
        assert_eq!(count, 35);
        assert_eq!(batch(state.path(), &ids, false, |_| true)?.len(), 40);
        Ok(())
    }
    #[test]
    fn import_is_atomic_and_deduplicates() -> Result<()> {
        let state = tempfile::tempdir()?;
        let root = tempfile::tempdir()?;
        let path = root.path().to_owned();
        assert!(remember_all(state.path(), &[path.clone(), path.join("missing")]).is_err());
        assert!(list(state.path())?.is_empty());
        let ids = remember_all(state.path(), &[path.clone(), path])?;
        assert_eq!(ids[0], ids[1]);
        assert_eq!(list(state.path())?.len(), 1);
        Ok(())
    }
    #[test]
    fn restart_does_not_restore_authority_or_follow_replacements() -> Result<()> {
        let state = tempfile::tempdir()?;
        let root = tempfile::tempdir()?;
        let path = root.path().join("中文 saved test");
        fs::create_dir(&path)?;
        let dir = state.path();
        let id = remember(dir, &path)?;
        assert_eq!(remember(dir, &path)?, id);
        assert!(remember(dir, dir).is_err());
        assert!(remember(dir, &root.path().join(".codex")).is_err());
        crate::recover(dir)?;
        assert_eq!(list(dir)?.len(), 1);
        assert!(authorize(dir, id, true, |_| false).is_err());
        assert!(!authorize(dir, id, false, |_| true)?.hash);
        fs::rename(&path, root.path().join("old"))?;
        fs::create_dir(&path)?;
        assert!(authorize(dir, id, true, |_| true).is_err());
        assert!(remember(dir, &path).is_err());
        forget(dir, id)?;
        let next = remember(dir, &path)?;
        assert_ne!(id, next);
        assert!(authorize(dir, id, true, |_| panic!("stale choice")).is_err());
        assert!(
            authorize(dir, next, true, |_| {
                forget(dir, next).unwrap();
                true
            })
            .is_err()
        );
        crate::recover(dir)?;
        assert!(list(dir)?.is_empty());
        Ok(())
    }
    #[test]
    fn batch_requires_all_confirmations_and_current_choices() -> Result<()> {
        let d = tempfile::tempdir()?;
        let root = tempfile::tempdir()?;
        let a = root.path().join("a");
        let b = root.path().join("b");
        std::fs::create_dir(&a)?;
        std::fs::create_dir(&b)?;
        let ids = [remember(d.path(), &a)?, remember(d.path(), &b)?];
        let parent = remember(d.path(), root.path())?;
        assert!(batch(d.path(), &[ids[0], ids[0]], false, |_| panic!()).is_err());
        assert!(batch(d.path(), &[parent, ids[0]], false, |_| true).is_err());
        let mut count = 0;
        assert!(
            batch(d.path(), &ids, false, |_| {
                count += 1;
                count < 2
            })
            .is_err()
        );
        crate::recover(d.path())?;
        assert_eq!(batch(d.path(), &ids, false, |_| true)?.len(), 2);
        let mut idx = 0;
        assert!(
            batch(d.path(), &ids, false, |_| {
                idx += 1;
                if idx == 2 {
                    forget(d.path(), ids[0]).unwrap()
                }
                true
            })
            .is_err()
        );
        assert!(batch(d.path(), &ids, false, |_| panic!()).is_err());
        assert_eq!(batch(d.path(), &ids[1..], false, |_| true)?.len(), 1);
        Ok(())
    }
    #[test]
    fn drive_and_extra_selection_are_independent() -> Result<()> {
        let state = tempfile::tempdir()?;
        let root = tempfile::tempdir()?;
        let dir = state.path();
        let drive = remember(dir, Path::new(r"C:\"))?;
        let extra = remember(dir, root.path())?;
        crate::recover(dir)?;
        assert_eq!(list(dir)?.len(), 2);
        // Never scan the drive in this test.
        forget(dir, drive)?;
        assert!(authorize(dir, drive, false, |_| panic!("removed")).is_err());
        let sealed: Vec<u8> = db(dir)?.query_row(
            "SELECT sealed FROM scan_choices WHERE id=?",
            [extra],
            |row| row.get(0),
        )?;
        assert!(decode(drive, &sealed).is_err());
        db(dir)?.execute("UPDATE scan_choices SET sealed=zeroblob(32)", [])?;
        assert!(list(dir)?[0].label.is_none());
        assert!(authorize(dir, extra, false, |_| panic!("tampered")).is_err());
        forget(dir, extra)?;
        Ok(())
    }
}
