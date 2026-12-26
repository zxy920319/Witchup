mod changes;
pub use changes::{directory_changes,growing_files};
use crate::Result;
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use std::path::Path;

#[derive(Default, Serialize, Clone, Debug)]
pub struct Summary {
    pub quick: bool,
    pub content_check: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub journal_directories: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mft_directories: Option<usize>,
    pub id: i64,
    pub status: String,
    pub files: u64,
    pub bytes: u64,
    pub allocated: Option<u64>,
    pub excluded: u64,
    pub links: u64,
    pub offline: u64,
    pub usn_checked: u64,
    pub reused: u64,
    pub errors: u64,
    pub ranges: Vec<String>,
    pub available: bool,
    pub started: i64,
    pub change: Option<Change>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub skill_totals: Vec<crate::skill_roots::Total>,
}
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub added: u64,
    pub removed: u64,
    pub resized: u64,
    pub delta: i64,
    pub same_size: Option<SameSize>,
}
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct SameSize {
    pub changed: u64,
    pub unverified: u64,
}
fn change_at(r: &rusqlite::Row<'_>) -> rusqlite::Result<Option<Change>> {
    let Some(added) = r.get::<_, Option<u64>>(10)? else {
        return Ok(None);
    };
    Ok(Some(Change {
        added,
        removed: r.get(11)?,
        resized: r.get(12)?,
        delta: r.get(13)?,
        same_size: match (r.get::<_, Option<u64>>(14)?, r.get::<_, Option<u64>>(15)?) {
            (Some(changed), Some(unverified)) => Some(SameSize {
                changed,
                unverified,
            }),
            _ => None,
        },
    }))
}
pub(crate) fn difference(
    tx: &rusqlite::Transaction<'_>,
    (previous, files, total): (i64, u64, u64),
    now: i64,
) -> Result<Option<Change>> {
    // Missing or truncated inventory must not turn into apparent growth.
    // A successful full scan can still publish a new baseline without a delta.
    let Some(bytes) = tx
        .query_row(
            "SELECT b.bytes-a.bytes FROM checkpoint a,checkpoint b
             WHERE a.run=?1 AND b.run=?2 AND a.files=?3 AND a.bytes=?4
             AND (SELECT count(*)=?3 AND count(bytes)=?3 AND coalesce(sum(bytes),0)=?4
                  FROM entries WHERE run=?1)",
            params![previous, now, files, total],
            |r| r.get(0),
        )
        .optional()?
    else {
        return Ok(None);
    };
    // Missing hashes (including protected and hard-linked files) cannot
    // establish content equality. Never reread a file to fill the gap.
    let (resized, same_size, matched): (u64, SameSize, u64) = tx.query_row(
        "WITH pairs AS (
           SELECT a.bytes=b.bytes AS equal_size,
             typeof(a.digest)='blob' AND length(a.digest)=32 AND
             typeof(b.digest)='blob' AND length(b.digest)=32 AS comparable,
             a.digest<>b.digest AS different
           FROM entries a JOIN entries b USING(path)
           WHERE a.run=?1 AND b.run=?2)
         SELECT count(*) FILTER(WHERE NOT equal_size),
                count(*) FILTER(WHERE equal_size AND comparable AND different),
                count(*) FILTER(WHERE equal_size AND NOT comparable), count(*)
         FROM pairs",
        params![previous, now],
        |r| {
            Ok((
                r.get(0)?,
                SameSize {
                    changed: r.get(1)?,
                    unverified: r.get(2)?,
                },
                r.get(3)?,
            ))
        },
    )?;
    // (run,path) is unique. Each matched pair consumes one row on each
    // side, so neither side needs another anti-join to find its remainder.
    let current: u64 = tx.query_row("SELECT count(*) FROM entries WHERE run=?", [now], |r| {
        r.get(0)
    })?;
    Ok(Some(Change {
        added: current - matched,
        removed: files - matched,
        resized,
        same_size: Some(same_size),
        delta: bytes,
    }))
}
#[derive(Serialize, Debug)]
pub struct Item {
    pub entry: i64,
    pub advice: Option<String>,
    pub path: String,
    pub bytes: u64,
    pub allocated: Option<u64>,
    pub category: String,
    pub precision: Option<String>,
    pub duplicate: bool,
    pub group_id: Option<i64>,
}
pub(crate) fn control(dir: &Path) -> Result<Connection> {
    crate::names::migrate_db(dir)?;
    let c = Connection::open(crate::names::db_path(dir))?;
    c.busy_timeout(std::time::Duration::from_secs(2))?;
    c.execute_batch("PRAGMA journal_mode=WAL;PRAGMA synchronous=FULL;
 CREATE TABLE IF NOT EXISTS file_preferences(id INTEGER PRIMARY KEY AUTOINCREMENT,path TEXT UNIQUE NOT NULL,kind TEXT NOT NULL CHECK(kind IN ('keep','important','mute','later30','later90')),identity BLOB NOT NULL,expires INTEGER);
 CREATE TABLE IF NOT EXISTS drive_heads(drive TEXT PRIMARY KEY,id INTEGER NOT NULL);
 CREATE TABLE IF NOT EXISTS skill_totals(run INTEGER,position INTEGER,scope BLOB,count INTEGER,bytes INTEGER,net INTEGER,delta INTEGER,PRIMARY KEY(run,position));
 CREATE INDEX IF NOT EXISTS skills_by_scope ON skill_totals(scope,run);
 CREATE TABLE IF NOT EXISTS scan_ranges(id INTEGER PRIMARY KEY,sealed BLOB NOT NULL);
 CREATE TABLE IF NOT EXISTS scans(id INTEGER PRIMARY KEY AUTOINCREMENT,started INTEGER DEFAULT(unixepoch()),
 status TEXT NOT NULL,pid INTEGER,birth INTEGER,files INTEGER DEFAULT 0,bytes INTEGER DEFAULT 0,allocated INTEGER,
 excluded INTEGER DEFAULT 0,links INTEGER DEFAULT 0,offline INTEGER DEFAULT 0,errors INTEGER DEFAULT 0);
 CREATE TABLE IF NOT EXISTS duplicate_roots(id INTEGER PRIMARY KEY,sealed BLOB NOT NULL);
 CREATE TABLE IF NOT EXISTS scan_content_check(id INTEGER PRIMARY KEY,enabled INTEGER NOT NULL);
 CREATE TABLE IF NOT EXISTS scan_policy(id INTEGER PRIMARY KEY,policy INTEGER NOT NULL);
 CREATE TABLE IF NOT EXISTS scan_reuse(id INTEGER PRIMARY KEY,checked INTEGER NOT NULL,reused INTEGER NOT NULL);
 CREATE TABLE IF NOT EXISTS baselines(id INTEGER PRIMARY KEY,scope BLOB NOT NULL,
 added INTEGER,removed INTEGER,resized INTEGER,delta INTEGER);
 CREATE TABLE IF NOT EXISTS same_size_deltas(id INTEGER PRIMARY KEY,changed INTEGER NOT NULL,unverified INTEGER NOT NULL);")?;
    Ok(c)
}
pub(crate) fn inventory(dir: &Path) -> Result<Connection> {
    let c = Connection::open(dir.join("inventory.db"))?;
    c.execute_batch("PRAGMA journal_mode=WAL;
 CREATE TABLE IF NOT EXISTS entries(run INTEGER,path TEXT,bytes INTEGER,allocated INTEGER,category TEXT,digest BLOB,PRIMARY KEY(run,path));
 CREATE TABLE IF NOT EXISTS locations(run INTEGER,entry INTEGER,stamp BLOB NOT NULL,advice TEXT NOT NULL,PRIMARY KEY(run,entry));
 CREATE TRIGGER IF NOT EXISTS forget_location AFTER DELETE ON entries BEGIN
 DELETE FROM locations WHERE run=OLD.run AND entry=OLD.rowid;
 END;
 CREATE INDEX IF NOT EXISTS by_size ON entries(run,bytes DESC,path);
 CREATE INDEX IF NOT EXISTS by_digest ON entries(run,digest);
 CREATE TABLE IF NOT EXISTS quick_journal(run INTEGER PRIMARY KEY,data BLOB NOT NULL,digest BLOB NOT NULL,listed INTEGER NOT NULL);
 CREATE TABLE IF NOT EXISTS checkpoint(run INTEGER PRIMARY KEY,files INTEGER,bytes INTEGER);
 CREATE TABLE IF NOT EXISTS space_layers(run INTEGER,prefix TEXT,page TEXT,PRIMARY KEY(run,prefix));
 CREATE TRIGGER IF NOT EXISTS forget_layers AFTER DELETE ON checkpoint BEGIN DELETE FROM space_layers WHERE run=OLD.run; END;

 CREATE TABLE IF NOT EXISTS discovery_markers(run INTEGER,parent TEXT,name TEXT,kind TEXT,PRIMARY KEY(run,parent,name));
 CREATE TRIGGER IF NOT EXISTS forget_markers AFTER DELETE ON checkpoint BEGIN DELETE FROM discovery_markers WHERE run=OLD.run; END;
 CREATE TABLE IF NOT EXISTS mft_usage(run INTEGER PRIMARY KEY,used INTEGER NOT NULL);
 CREATE TRIGGER IF NOT EXISTS forget_mft AFTER DELETE ON checkpoint BEGIN DELETE FROM mft_usage WHERE run=OLD.run; END;
 CREATE TRIGGER IF NOT EXISTS forget_journal AFTER DELETE ON checkpoint BEGIN DELETE FROM quick_journal WHERE run=OLD.run; END;
 -- Publish the checkpoint last. A later edit invalidates the affected
 -- snapshot even when its row count and total size stay unchanged.
 CREATE TRIGGER IF NOT EXISTS invalidate_insert AFTER INSERT ON entries BEGIN
   DELETE FROM checkpoint WHERE run=NEW.run;
 END;
 CREATE TRIGGER IF NOT EXISTS invalidate_delete AFTER DELETE ON entries BEGIN
   DELETE FROM checkpoint WHERE run=OLD.run;
 END;
 CREATE TRIGGER IF NOT EXISTS invalidate_update AFTER UPDATE ON entries BEGIN
   DELETE FROM checkpoint WHERE run=OLD.run OR run=NEW.run;
 END;")?;
    Ok(c)
}
pub(crate) fn range_key(id: i64) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    Sha256::digest(format!("scan-ranges-v1-{id}")).into()
}
pub(crate) fn remember_drives(c:&Connection,id:i64,ranges:&[String])->Result<()>{
    for label in ranges {
        let path=label.split_once(" · ").map_or(label.as_str(),|(_,p)|p);
        if path.len()==3 && path.ends_with(":\\") && path.as_bytes()[0].is_ascii_alphabetic(){
            c.execute("INSERT INTO drive_heads VALUES(?,?) ON CONFLICT(drive) DO UPDATE SET id=excluded.id WHERE excluded.id>drive_heads.id",params![path.to_ascii_uppercase(),id])?;
        }
    }
    Ok(())
}
mod drives;
pub use drives::combined;
pub(crate) use drives::{browse,ranges,original};
pub fn history(dir: &Path) -> Result<Vec<Summary>> {
    let c = control(dir)?;
    let idx = inventory(dir)?;
    let mut stmt=c.prepare("SELECT id,status,files,bytes,allocated,excluded,links,offline,errors,started,added,removed,resized,delta,changed,unverified,coalesce(checked,0),coalesce(reused,0),sealed,coalesce(policy=4,0),enabled
        FROM scans LEFT JOIN scan_content_check USING(id) LEFT JOIN scan_policy USING(id) LEFT JOIN scan_ranges USING(id) LEFT JOIN scan_reuse USING(id) LEFT JOIN baselines USING(id) LEFT JOIN same_size_deltas USING(id) WHERE id IN (SELECT id FROM scans ORDER BY id DESC LIMIT 50) OR id IN (SELECT id FROM drive_heads) ORDER BY id DESC")?;
    Ok(stmt
        .query_map([], |r| {
            Ok(Summary {
                mft_directories: idx
                    .query_row(
                        "SELECT used FROM mft_usage JOIN checkpoint USING(run) WHERE run=?",
                        [r.get::<_, i64>(0)?],
                        |row| row.get(0),
                    )
                    .optional()?,
                journal_directories: idx
                    .query_row(
                        "SELECT listed FROM quick_journal JOIN checkpoint USING(run) WHERE run=?",
                        [r.get::<_, i64>(0)?],
                        |row| row.get(0),
                    )
                    .optional()?,
                id: r.get(0)?,
                status: r.get(1)?,
                files: r.get(2)?,
                bytes: r.get(3)?,
                allocated: r.get(4)?,
                excluded: r.get(5)?,
                links: r.get(6)?,
                offline: r.get(7)?,
                errors: r.get(8)?,
                quick: r.get(19)?,
                content_check: !r.get::<_, bool>(19)? && match r.get::<_, Option<bool>>(20)? {
                    Some(enabled) => enabled,
                    None => idx.query_row(
                        "SELECT EXISTS(SELECT 1 FROM entries WHERE run=? AND digest IS NOT NULL)",
                        [r.get::<_, i64>(0)?],
                        |row| row.get(0),
                    )?,
                },
                available: idx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM checkpoint WHERE run=? AND files=? AND bytes=?)",
                    params![
                        r.get::<_, i64>(0)?,
                        r.get::<_, u64>(2)?,
                        r.get::<_, u64>(3)?
                    ],
                    |row| row.get(0),
                )?,
                ranges: r
                    .get::<_, Option<Vec<u8>>>(18)?
                    .and_then(|b| {
                        crate::coordinator::local_data(range_key(r.get(0).ok()?), &b, false).ok()
                    })
                    .and_then(|b| serde_json::from_slice(&b).ok())
                    .unwrap_or_default(),
                started: r.get(9)?,
                change: change_at(r)?,
                skill_totals: crate::skill_roots::history(&c,r.get(0)?)?,
                usn_checked: r.get(16)?,
                reused: r.get(17)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?)
}
/// Run once, after acquiring the single-instance lock. Never relaunch old work.
pub fn recover(dir: &Path) -> Result<()> {
    let mut cleanup = recover_for_startup(dir)?;
    while cleanup.step()? {}
    Ok(())
}

/// Repair interrupted work and invalidate expired snapshots before publishing
/// history. The caller can reclaim the now-unreachable rows off the UI thread.
pub fn recover_for_startup(dir: &Path) -> Result<InventoryCleanup> {
    crate::names::migrate_app_data(dir)?;
    crate::coordinator::Ledger::open(dir)?.interrupt_unfinished()?;
    let c = control(dir)?;
    c.execute(
        "UPDATE scans SET status='interrupted' WHERE status IN ('pending','running')",
        [],
    )?;
    // Older builds labelled access failures as complete. Correct that
    // classification before choosing the two inventories to retain.
    c.execute(
        "UPDATE scans SET status='partial' WHERE status='complete' AND (errors>0 OR offline>0)",
        [],
    )?;
    let last = c
        .query_row(
            "SELECT max(id) FROM scans WHERE status='complete'",
            [],
            |r| r.get::<_, Option<i64>>(0),
        )?
        .unwrap_or(-1);
    let partial: i64 = c.query_row(
        "SELECT coalesce(max(id),-1) FROM scans WHERE status='partial' AND id>?",
        [last],
        |r| r.get(0),
    )?;
    let rows=history(dir)?;
    for row in rows.iter().filter(|s|s.available && matches!(s.status.as_str(),"complete"|"partial")){remember_drives(&c,row.id,&row.ranges)?;}
    let retained=drives::retained(&rows);
    let mut idx = inventory(dir)?;
    let tx = idx.transaction()?;
    tx.execute_batch("CREATE TEMP TABLE keep(id INTEGER PRIMARY KEY)")?;
    for id in c.prepare("SELECT id FROM scans JOIN scan_ranges USING(id) WHERE status IN ('complete','partial') ORDER BY id DESC LIMIT 10")?.query_map([],|r|r.get::<_,i64>(0))?{
      tx.execute("INSERT INTO keep VALUES(?)",[id?])?;
    }
    tx.execute("INSERT OR IGNORE INTO keep VALUES(?),(?)", [last, partial])?;
    for id in retained {tx.execute("INSERT OR IGNORE INTO keep VALUES(?)",[id])?;}
    let runs = retire_runs(&tx)?;
    tx.commit()?;
    if !runs.is_empty() {
        // Keep the random index pages hot across batches. Limit this extra
        // cache and the less frequent WAL checkpoints to the cleanup connection.
        idx.execute_batch("PRAGMA cache_size=-32768; PRAGMA wal_autocheckpoint=8192;")?;
    }
    Ok(InventoryCleanup { db: idx, runs })
}
// A NOT IN on entries visits every file on the UI thread, even on a clean
// restart. Seek directly to each next run using the (run, path) index.
// Include unpublished runs: an interrupted scan may have no checkpoint.
fn retire_runs(tx: &rusqlite::Transaction<'_>) -> Result<Vec<i64>> {
    let mut runs = tx.prepare(
        "WITH RECURSIVE runs(id) AS (
           SELECT min(run) FROM entries
           UNION ALL
           SELECT (SELECT min(run) FROM entries WHERE run > runs.id)
           FROM runs WHERE id IS NOT NULL
         ) SELECT id FROM runs WHERE id IS NOT NULL AND id NOT IN (SELECT id FROM keep)",
    )?;
    let stale = runs
        .query_map([], |r| r.get::<_, i64>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    // Hide expired snapshots atomically. Partial reclamation must never expose
    // an incomplete file list, even after shutdown in the middle of a batch.
    tx.execute(
        "DELETE FROM checkpoint WHERE run NOT IN (SELECT id FROM keep)",
        [],
    )?;
    Ok(stale)
}

/// A fixed set of run IDs captured before accepting new scans. Never run a
/// fresh "not in keep" query once the desktop can publish new checkpoints.
pub struct InventoryCleanup {
    db: Connection,
    runs: Vec<i64>,
}

impl InventoryCleanup {
    pub fn pending(&self) -> bool {
        !self.runs.is_empty()
    }

    /// One short, independently committed write. On restart retire_runs also
    /// finds unfinished runs without a checkpoint. Preserve newly published
    /// checkpoints even if a restored control DB reused a scan ID.
    pub fn step(&mut self) -> Result<bool> {
        const BATCH: usize = 4096;
        let Some(&id) = self.runs.last() else {
            return Ok(false);
        };
        let removed = self.db.execute(
            "DELETE FROM entries WHERE rowid IN (
                SELECT rowid FROM entries WHERE run=?1
                AND NOT EXISTS (SELECT 1 FROM checkpoint WHERE run=?1)
                LIMIT ?2
            )",
            params![id, BATCH],
        )?;
        if removed < BATCH {
            self.runs.pop();
        }
        Ok(self.pending())
    }
}

#[test]
fn startup_cleanup_yields_to_new_scans_and_resumes_after_interruption() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path();
    let control = control(dir)?;
    control.execute_batch(
        "INSERT INTO scans(id,status,files,bytes)
         VALUES(1,'complete',10000,10000),(2,'complete',1,42),(3,'running',0,0);",
    )?;
    let mut db = inventory(dir)?;
    db.execute_batch(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<10000)
         INSERT INTO entries(run,path,bytes) SELECT 1,i,1 FROM n;
         INSERT INTO locations SELECT run,rowid,x'01','old' FROM entries;
         INSERT INTO entries(run,path,bytes) VALUES(2,'retained',42);
         INSERT INTO checkpoint VALUES(1,10000,10000),(2,1,42);",
    )?;
    let mut cleanup = recover_for_startup(dir)?;
    let rows = history(dir)?;
    assert_eq!(rows[0].status, "interrupted");
    assert!(rows[1].available);
    assert!(!rows[2].available);
    let remaining = |db: &Connection| {
        db.query_row("SELECT count(*) FROM entries WHERE run=1", [], |r| r.get::<_, i64>(0))
    };
    assert_eq!(remaining(&db)?, 10000);
    assert!(cleanup.step()?);
    assert!((1..10000).contains(&remaining(&db)?));

    // A real foreground writer can publish between batches. Its run is
    // absent from the startup keep table and must still survive cleanup.
    let writer = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    writer.execute_batch(
        "INSERT INTO entries(run,path,bytes) VALUES(4,'new',27);
         INSERT INTO checkpoint VALUES(4,1,27);",
    )?;
    writer.commit()?;
    control.execute_batch(
        "INSERT INTO scans(id,status,files,bytes) VALUES(4,'partial',1,27);",
    )?;
    assert!(cleanup.step()?);
    drop(cleanup);
    recover(dir)?;
    assert_eq!(remaining(&db)?, 0);
    assert_eq!(db.query_row("SELECT count(*) FROM locations", [], |r| r.get::<_, i64>(0))?, 0);
    let rows = history(dir)?;
    assert!(rows.iter().filter(|s| s.available).map(|s| s.id).eq([4, 2]));
    assert!(!recover_for_startup(dir)?.pending());
    Ok(())
}

#[test]
fn startup_failed_batch_rolls_back_and_retries_without_touching_a_republished_run() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path();
    let db = inventory(dir)?;
    db.execute_batch(
        "INSERT INTO entries(run,path) VALUES(1,'one'),(2,'two'),(2,'three');
         CREATE TRIGGER fail_batch BEFORE DELETE ON entries WHEN OLD.path='three'
         BEGIN SELECT RAISE(ABORT,'simulated I/O failure'); END;",
    )?;
    let mut cleanup = recover_for_startup(dir)?;
    assert!(cleanup.step().is_err());
    assert!(cleanup.pending());
    assert_eq!(db.query_row("SELECT count(*) FROM entries", [], |r| r.get::<_, i64>(0))?, 3);
    db.execute_batch("DROP TRIGGER fail_batch; INSERT INTO checkpoint VALUES(1,1,0);")?;
    while cleanup.step()? {}
    assert_eq!(db.query_row("SELECT path FROM entries", [], |r| r.get::<_, String>(0))?, "one");
    assert_eq!(db.query_row("SELECT run FROM checkpoint", [], |r| r.get::<_, i64>(0))?, 1);
    Ok(())
}

#[test]
fn startup_prunes_only_stale_runs() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut db = inventory(tmp.path())?;
    let tx = db.transaction()?;
    tx.execute_batch(
        "CREATE TEMP TABLE keep(id INTEGER PRIMARY KEY);
        INSERT INTO keep VALUES(2),(9);
        INSERT INTO entries(run,path) VALUES(1,'old'),(2,'a'),(2,'b'),(5,'unfinished'),(9,'new');
        INSERT INTO checkpoint(run) VALUES(1),(2),(7),(9);",
    )?;
    tx.commit()?;
    for _ in 0..2 {
        let tx = db.transaction()?;
        let runs = retire_runs(&tx)?;
        tx.commit()?;
        let mut cleanup = InventoryCleanup { db, runs };
        while cleanup.step()? {}
        db = cleanup.db;
        let tx = &db;
        assert_eq!(
            tx.query_row("SELECT count(*) FROM entries", [], |r| r.get::<_, i64>(0))?,
            3
        );
        assert_eq!(
            tx.query_row(
                "SELECT count(*) FROM checkpoint WHERE run IN (2,9)",
                [],
                |r| r.get::<_, i64>(0)
            )?,
            2
        );
        assert_eq!(
            tx.query_row("SELECT count(*) FROM checkpoint", [], |r| r
                .get::<_, i64>(0))?,
            2
        );
    }
    Ok(())
}
pub fn page(dir: &Path, id: i64, filter: &str, offset: u32) -> Result<Vec<Item>> {
    selected_page(dir, id, filter, offset, false, None)
}
pub fn model_page(dir: &Path, id: i64, filter: &str, offset: u32) -> Result<Vec<Item>> {
    selected_page(dir, id, filter, offset, true, None)
}
#[derive(serde::Serialize)]
pub struct Folder {
    pub name: String, // Empty for the files directly under this prefix.
    pub files: u64,
    pub bytes: u64,
    pub total: u64,
}
pub fn folders(dir: &Path, id: i64, prefix: &str, offset: u32) -> Result<Vec<Folder>> {
    if prefix.len() > 32768
        || prefix.contains(['/', '\0'])
        || (!prefix.is_empty() && !prefix.ends_with('\\'))
    {
        return Err("invalid prefix".into());
    }
    snapshot(dir, id, true, |tx| {
        // A literal index prefix only. Never resolve a renderer string on disk.
        let mut stmt=tx.prepare("WITH relative AS (
            SELECT substr(path,length(?2)+1) AS tail,bytes FROM entries
            WHERE run=?1 AND substr(path,1,length(?2))=?2
        ) SELECT substr(tail,1,instr(tail,char(92))) AS name,count(*),sum(bytes) AS size,sum(sum(bytes)) OVER ()
        FROM relative GROUP BY name ORDER BY size DESC,name LIMIT 51 OFFSET ?3")?;
        Ok(stmt
            .query_map(params![id, prefix, offset], |r| {
                Ok(Folder {
                    name: r.get(0)?,
                    files: r.get(1)?,
                    bytes: r.get(2)?,
                    total: r.get(3)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?)
    })
}
pub fn selected_page(
    dir: &Path,
    id: i64,
    filter: &str,
    offset: u32,
    models: bool,
    duplicate_min: Option<u64>,
) -> Result<Vec<Item>> {
    read_page(dir, id, filter, offset, models, duplicate_min, false, "")
}
pub fn history_page(
    dir: &Path,
    id: i64,
    filter: &str,
    offset: u32,
    models: bool,
    duplicate_min: Option<u64>,
) -> Result<Vec<Item>> {
    read_page(dir, id, filter, offset, models, duplicate_min, true, "")
}
pub fn scoped_page(
    dir: &Path,
    id: i64,
    filter: &str,
    offset: u32,
    models: bool,
    duplicate_min: Option<u64>,
    prefix: &str,
) -> Result<Vec<Item>> {
    read_page(dir, id, filter, offset, models, duplicate_min, true, prefix)
}
#[allow(clippy::too_many_arguments)]
fn read_page(
    dir: &Path,
    id: i64,
    filter: &str,
    offset: u32,
    models: bool,
    duplicate_min: Option<u64>,
    archive: bool,
    prefix: &str,
) -> Result<Vec<Item>> {
    if filter.len() > 512 || filter.contains('\0') {
        return Err("invalid filter".into());
    }
    browse(dir, id, archive, |tx| {
        let order = if duplicate_min.is_some() {
            "bytes DESC,8,path"
        } else {
            "bytes DESC,path"
        };
        let mut s=tx.prepare(&format!("SELECT e.path,e.bytes,e.allocated,e.category,CASE WHEN e.digest IS NULL THEN 0 ELSE EXISTS(SELECT 1 FROM entries o WHERE o.run=e.run AND o.digest=e.digest AND o.path<>e.path) END,e.rowid,(SELECT advice FROM locations WHERE run=e.run AND entry=e.rowid),CASE WHEN ?5 IS NOT NULL THEN (SELECT min(o.rowid) FROM entries o WHERE o.run=e.run AND o.digest=e.digest) END FROM entries e WHERE run=?1 AND (?4=0 OR category IN ('model','model_partial','model_disabled','model_blob')) AND (?6='' OR instr(path,?6)=1) AND instr(lower(path),lower(?2))>0 AND (?5 IS NULL OR (e.bytes>=?5 AND EXISTS(SELECT 1 FROM entries o WHERE o.run=e.run AND o.digest=e.digest AND o.path<>e.path))) ORDER BY {order} LIMIT 51 OFFSET ?3"))?;
        Ok(s.query_map(
            params![id, filter, offset, models, duplicate_min, prefix],
            |r| {
                let path: String = r.get(0)?;
                let category: String = r.get(3)?;
                Ok(Item {
                    precision: crate::models::precision(&path, &category),
                    path,
                    bytes: r.get(1)?,
                    allocated: r.get(2)?,
                    category,
                    duplicate: r.get(4)?,
                    group_id: r.get(7)?,
                    entry: r.get(5)?,
                    advice: r.get(6)?,
                })
            },
        )?
        .collect::<rusqlite::Result<_>>()?)
    })
}
pub(crate) fn published<T>(
    dir: &Path,
    id: i64,
    read: impl FnOnce(&rusqlite::Transaction<'_>) -> Result<T>,
) -> Result<T> {
    snapshot(dir, id, false, read)
}
pub(crate) fn snapshot<T>(
    dir: &Path,
    id: i64,
    archive: bool,
    read: impl FnOnce(&rusqlite::Transaction<'_>) -> Result<T>,
) -> Result<T> {
    snapshot_read(dir, id, archive, false, read)
}
fn snapshot_read<T>(
    dir: &Path,
    id: i64,
    archive: bool,
    cache: bool,
    read: impl FnOnce(&rusqlite::Transaction<'_>) -> Result<T>,
) -> Result<T> {
    let c = control(dir)?;
    let idx = inventory(dir)?;
    let valid = c
        .query_row(
            "SELECT id,files,bytes FROM scans WHERE status IN ('complete','partial') AND (? IS NULL OR id=?) ORDER BY id DESC LIMIT 1",
            params![archive.then_some(id),id],
            |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, u64>(1)?,
                    r.get::<_, u64>(2)?,
                ))
            },
        )
        .optional()?;
    let Some((latest, files, bytes)) = valid else {
        return Err("snapshot expired".into());
    };
    if latest != id {
        return Err("snapshot expired".into());
    }
    let tx = idx.unchecked_transaction()?;
    if !tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM checkpoint WHERE run=? AND files=? AND bytes=?)",
        params![id, files, bytes],
        |r| r.get::<_, bool>(0),
    )? {
        return Err("rebuild required".into());
    }

    let value = read(&tx)?;
    if cache {
        tx.commit()?;
    }
    Ok(value)
}

const MODEL_CATEGORIES: &str = "('model','model_partial','model_disabled','model_blob')";

// Read the covering size index once for the top layers. Only the first 51
// individual files can make the first page (the index is ordered by size/name).
#[derive(Default)]
struct Layer {
    direct: u64,
    total: u64,
    files: Vec<SpaceEntry>,
    children: std::collections::HashMap<String, (u64, u64)>,
}
impl Layer {
    fn add(&mut self, tail: &str, n: u64) {
        self.total += n;
        if let Some((child, _)) = tail.split_once('\\') {
            let value = if let Some(value) = self.children.get_mut(child) {
                value
            } else {
                self.children.entry(child.into()).or_default()
            };
            value.0 += n;
            value.1 += 1;
        } else {
            self.direct += 1;
            if self.files.len() >= 51 {
                return;
            }
            self.files.push(SpaceEntry {
                name: tail.into(),
                folder: false,
                files: 1,
                bytes: n,
                items: 0,
                total: 0,
            })
        }
    }
    fn page(mut self) -> Vec<SpaceEntry> {
        let count = self.direct + self.children.len() as u64;
        self.files.extend(
            self.children
                .into_iter()
                .map(|(name, (bytes, files))| SpaceEntry {
                    name,
                    folder: true,
                    bytes,
                    files,
                    items: 0,
                    total: 0,
                }),
        );
        self.files.sort_unstable_by(|a, b| {
            b.bytes
                .cmp(&a.bytes)
                .then(a.name.cmp(&b.name))
                .then(a.folder.cmp(&b.folder))
        });
        self.files.truncate(51);
        for e in &mut self.files {
            e.total = self.total;
            e.items = count;
        }
        self.files
    }
}
fn map_layer(tx: &rusqlite::Transaction<'_>, id: i64, key: &str) -> Result<Vec<SpaceEntry>> {
    if let Some(json) = tx
        .query_row(
            "SELECT page FROM space_layers WHERE run=? AND prefix=?",
            params![id, key],
            |r| r.get::<_, String>(0),
        )
        .optional()?
    {
        let rows: Vec<SpaceEntry> = serde_json::from_str(&json)?;
        if rows.first().is_none_or(|r| r.items > 0) {
            return Ok(rows);
        }
    }
    let mut layers = std::collections::HashMap::<String, Layer>::new();
    let mut top = Layer::default();
    let mut stmt=tx.prepare(if key.is_empty(){
 "SELECT path,bytes FROM entries INDEXED BY by_size WHERE run=?1 ORDER BY bytes DESC,path"
 }else{
 "SELECT path,bytes FROM entries WHERE run=?1 AND path>=?2 AND path<?3 ORDER BY bytes DESC,path"
 })?;
    let end = format!("{}]", key.trim_end_matches('\\'));
    let mut rows = if key.is_empty() {
        stmt.query([id])?
    } else {
        stmt.query(params![id, key, end])?
    };
    while let Some(row) = rows.next()? {
        let path = row.get_ref(0)?.as_str()?;
        let n = row.get::<_, u64>(1)?;
        let tail = path.strip_prefix(key).ok_or("invalid path range")?;
        top.add(tail, n);
        if key.is_empty() {
            for (i, _) in path.match_indices('\\').take(2) {
                let prefix = &path[..=i];
                if let Some(layer) = layers.get_mut(prefix) {
                    layer.add(&path[i + 1..], n)
                } else if layers.len() < 512 {
                    let mut layer = Layer::default();
                    layer.add(&path[i + 1..], n);
                    layers.insert(prefix.into(), layer);
                }
            }
        }
    }
    drop(rows);
    let page = top.page();
    let mut put = tx.prepare("INSERT OR REPLACE INTO space_layers VALUES(?,?,?)")?;
    if put
        .execute(params![id, key, serde_json::to_string(&page)?])
        .is_ok()
    {
        for (prefix, layer) in layers {
            let _ = put.execute(params![id, prefix, serde_json::to_string(&layer.page())?]);
        }
    }
    Ok(page)
}

#[derive(Serialize, serde::Deserialize, Debug)]
pub struct SpaceEntry {
    #[serde(default)]
    pub items: u64,
    pub name: String,
    pub folder: bool,
    pub files: u64,
    pub bytes: u64,
    pub total: u64,
}

pub fn map_file(dir: &Path, id: i64, path: &str) -> Result<Item> {
    published(dir, id, |tx| {
        Ok(tx.query_row(
            "SELECT e.rowid,e.bytes,e.allocated,e.category,l.advice,
             EXISTS(SELECT 1 FROM entries o WHERE o.run=e.run AND o.digest=e.digest AND o.path<>e.path)
             FROM entries e LEFT JOIN locations l ON l.run=e.run AND l.entry=e.rowid
             WHERE e.run=? AND e.path=?",
            params![id,path],
            |r| Ok(Item {
                entry:r.get(0)?, path:path.into(), bytes:r.get(1)?, allocated:r.get(2)?,
                category:r.get(3)?, advice:r.get(4)?, duplicate:r.get(5)?,
                precision:None, group_id:None,
            }),
        )?)
    })
}
// Prefix is an exact index key, never a filesystem location or a LIKE pattern.
pub fn space_page(
    dir: &Path,
    id: i64,
    prefix: &str,
    filter: &str,
    models_only: bool,
    offset: u32,
) -> Result<Vec<SpaceEntry>> {
    space_query(dir, id, prefix, filter, models_only, offset, None, false)
}
#[allow(clippy::too_many_arguments)]
pub fn space_query(
    dir: &Path,
    id: i64,
    prefix: &str,
    filter: &str,
    models_only: bool,
    offset: u32,
    duplicate_min: Option<u64>,
    archive: bool,
) -> Result<Vec<SpaceEntry>> {
    if prefix.len() > 131072
        || prefix.contains(['\0', '/', ':'])
        || (!prefix.is_empty() && prefix.split('\\').any(|p| matches!(p, "" | "." | "..")))
    {
        return Err("invalid index prefix".into());
    }
    let key = if prefix.is_empty() {
        String::new()
    } else {
        format!("{prefix}\\")
    };
    if filter.len() > 512 || filter.contains('\0') {
        return Err("invalid filter".into());
    }
    if id>0 && duplicate_min.is_none() && filter.is_empty() && !models_only && offset == 0 {
        return snapshot_read(dir, id, archive, true, |tx| map_layer(tx, id, &key));
    }
    browse(dir, id, archive, |tx| {
        let mut stmt = tx.prepare(&format!(
            "WITH paths AS (
                SELECT substr(path,length(?2)+1) AS tail,bytes FROM entries e
                WHERE run=?1 AND instr(path,?2)=1 AND instr(lower(path),lower(?3))>0
                AND (?4=0 OR category IN {MODEL_CATEGORIES})
                AND (?6 IS NULL OR (e.bytes>=?6 AND EXISTS(SELECT 1 FROM entries o WHERE o.run=e.run AND o.digest=e.digest AND o.path<>e.path)))
            ), children AS (
                SELECT CASE WHEN instr(tail,'\\')>0 THEN substr(tail,1,instr(tail,'\\')-1)
                       ELSE tail END AS child, instr(tail,'\\')>0 AS folder,bytes FROM paths
            )
            SELECT child,folder,count(*),sum(bytes) AS amount,sum(sum(bytes)) OVER (),count(*) OVER ()
            FROM children GROUP BY child,folder ORDER BY amount DESC,child,folder LIMIT 51 OFFSET ?5"
        ))?;
        Ok(stmt
            .query_map(
                params![id, key, filter, models_only, offset, duplicate_min],
                |r| {
                    Ok(SpaceEntry {
                        items: r.get(5)?,
                        name: r.get(0)?,
                        folder: r.get(1)?,
                        files: r.get(2)?,
                        bytes: r.get(3)?,
                        total: r.get(4)?,
                    })
                },
            )?
            .collect::<rusqlite::Result<_>>()?)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn directory_totals_and_duplicates_are_snapshot_scoped() -> Result<()> {
        let dir = tempfile::tempdir()?;
        control(dir.path())?.execute(
            "INSERT INTO scans(id,status,files,bytes) VALUES(1,'complete',5,26)",
            [],
        )?;
        let db = inventory(dir.path())?;
        db.execute_batch(r"INSERT INTO entries VALUES (1,'a%\内\one',5,5,'model',zeroblob(32)), (1,'a%\two',5,5,'other',zeroblob(32)), (1,'abc\three',5,5,'other',randomblob(32)), (1,'four',5,5,'other',NULL), (1,'five',6,6,'other',NULL);
INSERT INTO checkpoint VALUES(1,5,26);")?;
        let map = space_page(dir.path(), 1, "", "", false, 0)?;
        assert_eq!(map[0].name, "a%");
        assert_eq!(map[0].total, 26);
        assert_eq!(map[0].items, 4);
        let dup = space_query(dir.path(), 1, "", "", false, 0, Some(0), false)?;
        assert_eq!((dup.len(), dup[0].items, dup[0].total), (1, 1, 10));
        assert_eq!(
            space_query(dir.path(), 1, "a%", "one", true, 0, Some(0), false)?[0].total,
            5
        );
        assert!(space_query(dir.path(), 1, "", "", false, 0, Some(6), false)?.is_empty());
        assert_eq!(map_file(dir.path(), 1, r"a%\two")?.bytes, 5);
        assert_eq!(space_page(dir.path(), 1, "a%", "", false, 0)?[0].files, 1);
        assert_eq!(
            space_page(dir.path(), 1, "a%\\内", "", false, 0)?[0].name,
            "one"
        );
        let root = folders(dir.path(), 1, "", 0)?;
        assert_eq!(root.len(), 3);
        assert_eq!(
            (&*root[0].name, root[0].files, root[0].bytes, root[0].total),
            ("", 2, 11, 26)
        );
        let sub = folders(dir.path(), 1, "a%\\", 1)?;
        assert_eq!((&*sub[0].name, sub[0].total), ("内\\", 10));
        assert_eq!(folders(dir.path(), 1, "a%\\内\\", 0)?[0].bytes, 5);
        assert_eq!(
            selected_page(dir.path(), 1, "", 0, false, Some(0))?.len(),
            2
        );
        assert_eq!(
            selected_page(dir.path(), 1, "one", 0, true, Some(0))?.len(),
            1
        );
        assert!(folders(dir.path(), 2, "", 0).is_err());
        db.execute("DELETE FROM entries", [])?;
        assert_eq!(
            db.query_row("SELECT COUNT(*) FROM space_layers", [], |r| r
                .get::<_, usize>(0))?,
            0
        );
        assert!(folders(dir.path(), 1, "", 0).is_err());
        Ok(())
    }
    #[test]
    fn published_index_rejects_edits_until_rebuilt() -> Result<()> {
        let dir = tempfile::tempdir()?;
        control(dir.path())?.execute(
            "INSERT INTO scans(id,status,files,bytes) VALUES(1,'complete',1,5)",
            [],
        )?;
        let db = inventory(dir.path())?;
        db.execute_batch(
            "INSERT INTO entries VALUES(2,'owned',5,5,'other',NULL);
                          INSERT INTO checkpoint VALUES(2,1,5);",
        )?;
        for edit in [
            "UPDATE entries SET path='b' WHERE run=1",
            "UPDATE entries SET digest=x'ff' WHERE run=1",
            "DELETE FROM entries WHERE run=1",
            "INSERT INTO entries VALUES(1,'extra',0,0,'other',NULL)",
        ] {
            db.execute_batch(
                "DELETE FROM entries WHERE run=1;
                              INSERT INTO entries VALUES(1,'a',5,5,'other',NULL);
                              INSERT INTO checkpoint VALUES(1,1,5);",
            )?;
            assert_eq!(page(dir.path(), 1, "", 0)?.len(), 1);
            db.execute(edit, [])?;
            assert!(page(dir.path(), 1, "", 0).is_err());
            assert!(space_page(dir.path(), 1, "", "", false, 0).is_err());
            assert!(difference(&db.unchecked_transaction()?, (1, 1, 5), 2)?.is_none());
            assert_eq!(
                db.query_row("SELECT run FROM checkpoint", [], |r| r.get::<_, i64>(0))?,
                2
            );
        }
        Ok(())
    }
    #[test]
    fn incomplete_baseline_does_not_report_changes() -> Result<()> {
        let dir = tempfile::tempdir()?;
        control(dir.path())?.execute(
            "INSERT INTO scans(id,status,files,bytes) VALUES(1,'complete',1,5)",
            [],
        )?;
        let mut db = inventory(dir.path())?;
        db.execute_batch(
            "INSERT INTO entries(run,path,bytes,category) VALUES(1,'a',5,'other'),(2,'a',7,'other');
        INSERT INTO checkpoint VALUES(1,1,5),(2,1,7);",
        )?;
        assert_eq!(page(dir.path(), 1, "", 0)?.len(), 1);
        for damage in [
            "DELETE FROM entries WHERE run=1",
            "UPDATE entries SET bytes=6 WHERE run=1",
            "UPDATE entries SET bytes=NULL WHERE run=1",
            "DELETE FROM checkpoint WHERE run=1",
            "UPDATE checkpoint SET files=2 WHERE run=1",
        ] {
            let tx = db.transaction()?;
            assert_eq!(difference(&tx, (1, 1, 5), 2)?.unwrap().delta, 2);
            tx.execute(damage, [])?;
            assert!(difference(&tx, (1, 1, 5), 2)?.is_none());
            tx.rollback()?;
        }
        db.execute("UPDATE checkpoint SET bytes=6 WHERE run=1", [])?;
        assert!(page(dir.path(), 1, "", 0).is_err());
        Ok(())
    }
}

#[test]
#[ignore]
fn profile_local_snapshot() -> Result<()> {
    let path = crate::names::env_var("WUMODE_BENCH_DB", "WITCHUP_BENCH_DB")?;
    let db = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    db.execute_batch(
        "CREATE TEMP TABLE space_layers(run INTEGER,prefix TEXT,page TEXT,PRIMARY KEY(run,prefix))",
    )?;
    let tx = db.unchecked_transaction()?;
    let id = crate::names::env_var("WUMODE_BENCH_ID", "WITCHUP_BENCH_ID")?.parse::<i64>()?;
    let mut k = String::new();
    for _ in 0..3 {
        let now = std::time::Instant::now();
        let page = map_layer(&tx, id, &k)?;
        eprintln!("page {:?} rows {}", now.elapsed(), page.len());
        let now = std::time::Instant::now();
        assert_eq!(map_layer(&tx, id, &k)?.len(), page.len());
        eprintln!("cached {:?}", now.elapsed());
        k.push_str(&page.iter().find(|e| e.folder).ok_or("end")?.name);
        k.push('\\');
    }
    Ok(())
}
