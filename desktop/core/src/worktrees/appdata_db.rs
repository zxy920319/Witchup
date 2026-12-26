//! Compact an inventory without swapping live SQLite files. Check row identity
//! before writing, since locations.entry is an implicit entries.rowid reference.
use super::*;
use rusqlite::{
    Connection, OpenFlags,
    backup::{Backup, StepResult},
};

fn number(db: &Connection, sql: &str) -> crate::Result<u64> {
    Ok(db.query_row(sql, [], |r| r.get(0))?)
}
fn sizes(db: &Connection) -> crate::Result<(u64, u64)> {
    let page = number(db, "PRAGMA page_size")?;
    let count = number(db, "PRAGMA page_count")?;
    let free = number(db, "PRAGMA freelist_count")?;
    if free > count {
        return Err("盘点库页数异常".into());
    }
    for sql in [
        "SELECT run,path,category,digest FROM entries LIMIT 0",
        "SELECT run,entry,stamp,advice FROM locations LIMIT 0",
        "SELECT run,files,bytes FROM checkpoint LIMIT 0",
    ] {
        db.prepare(sql)?;
    }
    Ok((count * page, free * page))
}

pub(super) fn estimate(path: &Path) -> crate::Result<(u64, Value)> {
    let h = file(path, false)?;
    let id = unique_id(&h)?;
    crate::file_checks::single_stream(path)?;
    for ext in ["db-wal", "db-shm", "db-journal"] {
        let side = path.with_extension(ext);
        if fs::symlink_metadata(&side).is_ok() {
            unique_id(&file(&side, false)?)?;
        }
    }
    let db = Connection::open_with_flags(display(path), OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    db.busy_timeout(Duration::from_millis(250))?;
    let (size, free) = sizes(&db)?;
    Ok((
        free,
        json!([id, size, free, h.metadata()?.last_write_time()]),
    ))
}

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}
fn check(db: &Connection, schema: &str) -> crate::Result<()> {
    let result: String = db.query_row(&format!("PRAGMA {schema}.quick_check"), [], |r| r.get(0))?;
    if result != "ok" {
        return Err("盘点库完整性检查失败".into());
    }
    Ok(())
}
fn equivalent(db: &Connection) -> crate::Result<()> {
    // Compare using the rowid lookup, without sorting millions of file names.
    for (table, cols) in [
        ("entries", "run path bytes allocated category digest"),
        ("locations", "run entry stamp advice"),
        ("checkpoint", "run files bytes"),
    ] {
        let differs = cols
            .split_whitespace()
            .map(|k| format!("a.{k} IS NOT b.{k}"))
            .collect::<Vec<_>>()
            .join(" OR ");
        if number(db,&format!("SELECT (SELECT count(*) FROM main.{table}) != (SELECT count(*) FROM packed.{table}) OR EXISTS(
            SELECT 1 FROM main.{table} a LEFT JOIN packed.{table} b ON a.rowid=b.rowid WHERE b.rowid IS NULL OR {differs})"))?!=0{
            return Err("盘点记录或定位关系变化，已保留原库".into());
        }
    }
    Ok(())
}

pub(super) fn compact(
    path: &Path,
    expected: &Value,
    live: &impl Fn() -> bool,
) -> crate::Result<u64> {
    let dir = path.parent().ok_or("目录失效")?;
    let _pins = crate::scan::local_directory(dir)?;
    let h = File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    if h.metadata()?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
        || json!(unique_id(&h)?) != expected[0]
    {
        return Err("盘点库已变化".into());
    }
    let mut db = Connection::open_with_flags(display(path), OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    db.busy_timeout(Duration::from_secs(2))?;
    // Keep SQLite's exclusive lock across verification, backup and truncation.
    db.execute_batch(
        "PRAGMA trusted_schema=OFF; PRAGMA locking_mode=EXCLUSIVE; BEGIN EXCLUSIVE; COMMIT;",
    )?;
    let (size, free) = sizes(&db)?;
    if free == 0
        || size != expected[1]
        || free != expected[2]
        || json!(unique_id(&h)?) != expected[0]
    {
        return Err("库已变化，请复扫".into());
    }
    if available(dir).unwrap_or_default() < (size + (size - free) + 64 * 1024 * 1024) as i64 {
        return Err("整理所需临时空间不足".into());
    }
    let tmp = dir.join(format!(
        "inventory-{}.compact",
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)?
            .as_nanos()
    ));
    let created = File::options()
        .read(true)
        .write(true)
        .create_new(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .open(&tmp)?;
    let scratch = Scratch(tmp);
    let hold = created;
    let temp_id = unique_id(&hold)?;
    let dst = display(&scratch.0);
    check(&db, "main")?;
    if !live() {
        return Err("已暂停".into());
    }
    db.execute("VACUUM INTO ?1", [&dst])?;
    db.execute("ATTACH DATABASE ?1 AS packed", [&dst])?;
    check(&db, "packed")?;
    equivalent(&db)?;
    db.execute_batch("DETACH DATABASE packed")?;
    drop(hold);
    let _packed_pin = crate::scan::open(&scratch.0, false)?;
    if unique_id(&_packed_pin)? != temp_id {
        return Err("临时副本已变化".into());
    }
    let source = Connection::open_with_flags(dst, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let (packed, _) = sizes(&source)?;
    if !live() || packed >= size || json!(key(path)?) != expected[0] {
        return Err("库未缩小或已暂停".into());
    }
    // One SQLite backup transaction. An unfinished backup rolls back on drop.
    {
        let copy = Backup::new(&source, &mut db)?;
        if !matches!(copy.step(-1)?, StepResult::Done) {
            return Err("盘点库正在使用，请稍后重试".into());
        }
    }
    if number(&db, "PRAGMA wal_checkpoint(TRUNCATE)")? != 0 {
        return Err("待数据库写入完成后复扫".into());
    }
    check(&db, "main")?;
    if sizes(&db)?.0 != packed || h.metadata()?.len() != packed {
        return Err("未核实整理后的文件大小".into());
    }
    Ok(size - packed)
}

#[test]
fn appdata_compaction_keeps_sparse_location_ids_and_rejects_busy_writer() -> crate::Result<()> {
    let tmp = tempfile::tempdir()?;
    let path = tmp.path().join("inventory.db");
    let db = crate::store::inventory(tmp.path())?;
    db.execute_batch("INSERT INTO entries(rowid,run,path,bytes) VALUES(81,1,'file',7);
        INSERT INTO locations VALUES(1,81,x'01','test');
        INSERT INTO checkpoint VALUES(1,1,7);
        CREATE TABLE garbage(contents BLOB); INSERT INTO garbage VALUES(zeroblob(2097152)); DROP TABLE garbage;")?;
    drop(db);
    let (free, binding) = estimate(&path)?;
    assert!(free > 1024 * 1024);
    let busy = Connection::open(&path)?;
    busy.execute_batch("BEGIN IMMEDIATE")?;
    assert!(compact(&path, &binding, &|| true).is_err());
    drop(busy);
    assert!(compact(&path, &binding, &|| false).is_err());
    assert!(compact(&path, &binding, &|| true)? > 0);
    let db = Connection::open(path)?;
    assert_eq!(
        number(
            &db,
            "SELECT count(*) FROM entries e JOIN locations l ON e.rowid=l.entry AND e.run=l.run JOIN checkpoint c ON c.run=e.run WHERE e.path='file'"
        )?,
        1
    );
    Ok(())
}
