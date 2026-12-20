//! Session permission is held by the native host. Persist only last-run guards and aggregate counts.
use crate::{Result, store::control};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use std::{io::Write, path::Path};
fn db(dir: &Path) -> Result<Connection> {
    let c = Connection::open(dir.join("patrol.db"))?;
    c.execute_batch("CREATE TABLE IF NOT EXISTS patrol(id BLOB PRIMARY KEY,day TEXT NOT NULL,hour INTEGER NOT NULL);
 CREATE TABLE IF NOT EXISTS disk_samples(t INTEGER PRIMARY KEY,free INTEGER NOT NULL,notice INTEGER NOT NULL);")?;
    Ok(c)
}
pub fn due(
    dir: &Path,
    id: [u8; 16],
    hour: u8,
    now: i64,
    start: impl FnOnce() -> Result<()>,
) -> Result<bool> {
    if hour > 23 {
        return Err("hour".into());
    }
    let mut c = db(dir)?;
    let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let n=tx.execute("INSERT INTO patrol SELECT ?1,date(?2,'unixepoch','localtime'),?3 WHERE CAST(strftime('%H',?2,'unixepoch','localtime') AS INTEGER)>=?3
 ON CONFLICT(id) DO UPDATE SET day=excluded.day,hour=excluded.hour WHERE patrol.day<excluded.day",params![id,now,hour])?;
    if n == 0 {
        return Ok(false);
    }
    start()?;
    tx.commit()?;
    Ok(true)
}
const G: u64 = 1 << 30;
#[derive(Debug, PartialEq)]
pub enum Capacity {
    Clear,
    Suppressed,
    Notice(String),
}
pub fn capacity(dir: &Path, now: i64, limit: u32, delta: u32) -> Result<Capacity> {
    let mut free = 0;
    if unsafe {
        windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(
            windows_sys::w!("C:\\"),
            &mut free,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    } == 0
    {
        return Err(std::io::Error::last_os_error().into());
    }
    sample(dir, now, free, limit, delta)
}
fn sample(dir: &Path, now: i64, free: u64, limit: u32, delta: u32) -> Result<Capacity> {
    if limit == 0 || delta == 0 {
        return Err("invalid threshold".into());
    }
    let mut c = db(dir)?;
    let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    tx.execute("DELETE FROM disk_samples WHERE t<=?1-86400 OR t>?1", [now])?;
    let (last, alert): (Option<i64>, Option<i64>) = tx.query_row(
        "SELECT max(t),max(CASE WHEN notice=1 THEN t END) FROM disk_samples",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    if last.is_some_and(|t| now - t < 600) {
        return Ok(Capacity::Suppressed);
    }
    let old: Option<u64> = tx
        .query_row(
            "SELECT free FROM disk_samples ORDER BY t LIMIT 1",
            [],
            |r| r.get(0),
        )
        .optional()?;
    let mut notes = Vec::new();
    if free < u64::from(limit) * G {
        notes.push(format!("C 盘可用空间低于 {limit} GiB"))
    }
    if old.is_some_and(|x| x.saturating_sub(free) >= u64::from(delta) * G) {
        notes.push(format!("24 小时内可用空间减少至少 {delta} GiB"))
    }
    let send = !notes.is_empty() && alert.is_none_or(|t| now - t > 3600);
    tx.execute(
        "INSERT INTO disk_samples VALUES(?,?,?)",
        params![now, free, send],
    )?;
    tx.commit()?;
    Ok(if send {
        Capacity::Notice(notes.join(" · "))
    } else if notes.is_empty() {
        Capacity::Clear
    } else {
        Capacity::Suppressed
    })
}
#[derive(Serialize, serde::Deserialize, Copy, Clone)]
#[serde(rename_all = "lowercase")]
pub enum Period {
    Day,
    Week,
    Month,
}
#[derive(Serialize, Debug)]
pub struct Row {
    pub period: String,
    pub started: i64,
    pub scan: i64,
    pub bytes: u64,
    pub files: u64,
    pub excluded: u64,
    pub links: u64,
    pub errors: u64,
    pub offline: u64,
    pub delta: Option<i64>,
    pub days: u32,
}
pub fn rows(dir: &Path, period: Period) -> Result<Vec<Row>> {
    let c = control(dir)?;
    // Monday starts a week. One observation per local day, one latest snapshot per period.
    let mut q=c.prepare("WITH data AS (
 SELECT s.*,b.delta,date(started,'unixepoch','localtime') AS day FROM scans s JOIN baselines b USING(id) JOIN scan_policy p USING(id)
 WHERE status='complete' AND p.policy=3 AND b.scope=(SELECT scope FROM scans JOIN baselines USING(id) JOIN scan_policy USING(id) WHERE status='complete' AND policy=3 ORDER BY id DESC LIMIT 1)),
 groupset AS (SELECT *, CASE ?1 WHEN 0 THEN day WHEN 1 THEN date(day,'-6 days','weekday 1') ELSE date(day,'start of month') END AS first FROM data),
 periods AS (SELECT first,max(id) AS top,count(distinct day) AS n FROM groupset GROUP BY first ORDER BY first DESC LIMIT 90)
 SELECT first,started,id,bytes,files,excluded,links,errors,offline,delta,n FROM periods JOIN data ON id=top ORDER BY first")?;
    Ok(q.query_map([period as i32], |r| {
        Ok(Row {
            period: r.get(0)?,
            started: r.get(1)?,
            scan: r.get(2)?,
            bytes: r.get(3)?,
            files: r.get(4)?,
            excluded: r.get(5)?,
            links: r.get(6)?,
            errors: r.get(7)?,
            offline: r.get(8)?,
            delta: r.get(9)?,
            days: r.get(10)?,
        })
    })?
    .collect::<rusqlite::Result<_>>()?)
}
fn findings(dir: &Path, row: &Row) -> Result<String> {
    let c = crate::store::inventory(dir)?;
    let mut statement = c.prepare(
        "SELECT CASE l.advice WHEN 'protect' THEN 0 WHEN 'keep' THEN 1
        WHEN 'temporary' THEN 2 WHEN 'download' THEN 3 ELSE 4 END AS kind,
        count(*),sum(e.bytes) FROM entries e
        JOIN checkpoint p ON e.run=p.run AND p.files=?2 AND p.bytes=?3
        LEFT JOIN locations l ON l.run=e.run AND l.entry=e.rowid
        WHERE e.run=?1 GROUP BY kind ORDER BY kind",
    )?;
    let mut lines = String::new();
    let mut files = 0u64;
    let mut bytes = 0u64;
    let mut data = statement.query(params![row.scan, row.files, row.bytes])?;
    while let Some(item) = data.next()? {
        let kind: usize = item.get(0)?;
        let name = [
            "保护",
            "保留待确认",
            "临时文件待复核",
            "未完成下载待复核",
            "缺少判断依据",
        ][kind];
        let count: u64 = item.get(1)?;
        let size: u64 = item.get(2)?;
        files = files.checked_add(count).ok_or("invalid file count")?;
        bytes = bytes.checked_add(size).ok_or("invalid size")?;
        lines.push_str(&format!("- {name} · {count} 项 · {size} 字节\n"));
    }
    if files != row.files || bytes != row.bytes {
        return Ok("明细不可用，无法核对分类。请重新扫描。\n".into());
    }
    if files == 0 {
        return Ok("本次没有文件记录。\n".into());
    }
    Ok(lines)
}
pub fn export(
    dir: &Path,
    dest: &Path,
    period: Period,
    expected: i64,
    show: impl FnOnce(&Path) -> Result<()>,
) -> Result<bool> {
    let _pins = crate::scan::local_directory(dest)?;
    let data = rows(dir, period)?;
    let latest = data
        .last()
        .filter(|r| r.scan == expected)
        .ok_or("refresh report")?;
    let details = findings(dir, latest)?;
    let label = match period {
        Period::Day => "日",
        Period::Week => "周",
        Period::Month => "月",
    };
    let mut body = format!(
        "# Witchup · {label}报\n\n最新完整扫描范围 · 本地日期 · 每期末次完整样本，最多 90 期。逻辑字节差量相对同范围上次有效基线，非可回收空间。Git 工作树可能共享对象，不据此判断可删除性。\n\n|周期起点|记录天数|扫描编号|时间 Unix|文件|逻辑字节|差量|发现（排除 / 链接 / 错误 / 离线）|\n|---|---|---|---|---|---|---|---|\n"
    );
    for r in data {
        body.push_str(&format!(
            "|{}|{}|{}|{}|{}|{}|{}|{} / {} / {} / {}|\n",
            r.period,
            r.days,
            r.scan,
            r.started,
            r.files,
            r.bytes,
            r.delta.map_or("未知".into(), |x| x.to_string()),
            r.excluded,
            r.links,
            r.errors,
            r.offline
        ));
    }
    body.push_str(&format!("\n## 扫描 #{expected} 的文件分类\n\n{details}\n仅按扫描时的规则归类。请在桌面复查原文件、占用和保护规则。隔离不会立即释放空间。报告不含路径和文件正文。\n"));
    let mut f = tempfile::Builder::new()
        .prefix("Witchup-")
        .suffix(".md")
        .tempfile_in(dest)?;
    f.write_all(body.as_bytes())?;
    f.as_file().sync_all()?;
    let (_, path) = f.keep()?;
    Ok(show(&path).is_ok())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restart_busy_missed_and_repeated_hour() -> Result<()> {
        let d = tempfile::tempdir()?;
        let dir = d.path();
        let t: i64 =
            db(dir)?.query_row("SELECT unixepoch('2026-02-01 09:00:00','utc')", [], |r| {
                r.get(0)
            })?;
        assert!(!due(dir, [1; 16], 10, t, || panic!())?);
        assert!(due(dir, [1; 16], 10, t + 4000, || Err("busy".into())).is_err());
        assert!(due(dir, [1; 16], 10, t + 8000, || Ok(()))?);
        crate::recover(dir)?;
        assert!(!due(dir, [1; 16], 10, t + 9000, || panic!())?);
        assert!(due(dir, [1; 16], 10, t + 86400 + 4000, || Ok(()))?);
        assert!(!due(dir, [1; 16], 10, t + 4000, || panic!())?);
        Ok(())
    }
    #[test]
    fn alerts_window() -> Result<()> {
        let d = tempfile::tempdir()?;
        let p = d.path();
        use Capacity::*;
        assert_eq!(sample(p, 0, 120 * G, 100, 20)?, Clear);
        assert!(matches!(sample(p,600,100*G,100,20)?,Notice(s) if s.starts_with("24")));
        assert_eq!(sample(p, 4200, 99 * G, 100, 20)?, Suppressed);
        assert!(matches!(sample(p,4800,99*G,100,20)?,Notice(s) if s.contains('·')));
        assert_eq!(sample(p, 86400, 100 * G, 100, 20)?, Clear);
        assert!(matches!(sample(p,87000,99*G,100,20)?,Notice(s) if s.starts_with("C 盘")));
        let other = tempfile::tempdir()?;
        let p = other.path();
        assert!(sample(p, 0, 120 * G, 0, 3).is_err());
        assert_eq!(sample(p, 0, 120 * G, 110, 3)?, Clear);
        assert!(matches!(sample(p,600,117*G,110,3)?,Notice(s) if s.contains("3 GiB")));
        assert_eq!(sample(p, 1200, 120 * G, 110, 3)?, Clear);
        assert!(
            matches!(sample(p,4800,109*G,110,3)?,Notice(s) if s.contains("110 GiB")&&s.contains("3 GiB"))
        );
        Ok(())
    }
    #[test]
    fn periods_are_scoped_and_export_has_no_paths() -> Result<()> {
        let d = tempfile::tempdir()?;
        let dir = d.path();
        let c = control(dir)?;
        assert!(rows(dir, Period::Day)?.is_empty());
        for (i, date) in [
            "2026-01-30",
            "2026-01-31",
            "2026-02-01",
            "2026-02-02",
            "2026-02-02",
            "2026-02-02",
        ]
        .iter()
        .enumerate()
        {
            c.execute("INSERT INTO scans(id,status,started,bytes) VALUES(?,'complete',unixepoch(?,'utc'),?)",params![i+1,date,i])?;
            c.execute(
                "INSERT INTO baselines(id,scope) VALUES(?,?)",
                params![i + 1, [u8::from(i > 0); 32]],
            )?;
            c.execute("INSERT INTO scan_policy VALUES(?,3)", [i + 1])?;
        }
        assert_eq!(rows(dir, Period::Day)?.len(), 3);
        for period in [Period::Week, Period::Month] {
            let data = rows(dir, period)?;
            assert_eq!(data.len(), 2);
            assert_eq!(data[1].scan, 6);
            assert_eq!(data[0].days + data[1].days, 3);
        }
        c.execute(
            "UPDATE scans SET files=2,errors=1,excluded=3 WHERE id=6",
            [],
        )?;
        c.execute("UPDATE baselines SET delta=1 WHERE id=6", [])?;
        let inv = crate::store::inventory(dir)?;
        for (name, amount, kind) in [("private.tmp", 3, "temporary"), ("secret.txt", 2, "keep")] {
            inv.execute(
                "INSERT INTO entries VALUES(6,?,?,NULL,'other',NULL)",
                params![name, amount],
            )?;
            inv.execute(
                "INSERT INTO locations VALUES(6,?,zeroblob(32),?)",
                params![inv.last_insert_rowid(), kind],
            )?;
        }
        let current = rows(dir, Period::Day)?.pop().unwrap();
        assert!(findings(dir, &current)?.contains("明细不可用"));
        inv.execute("INSERT INTO checkpoint VALUES(6,2,5)", [])?;
        let out = tempfile::tempdir()?;
        assert!(export(dir, out.path(), Period::Week, 5, |_| panic!()).is_err());
        assert!(export(dir, out.path(), Period::Week, 6, |path| {
            let s = std::fs::read_to_string(path)?;
            assert!(
                s.contains("Git")
                    && s.contains("2026-01-26|2")
                    && s.contains("|2|5|1|3 / 0 / 1 / 0|")
                    && s.contains("临时文件待复核 · 1 项 · 3 字节")
                    && s.contains("保留待确认 · 1 项 · 2 字节")
                    && !s.contains("private.tmp")
                    && !s.contains("secret.txt")
                    && path.parent() == Some(out.path())
                    && !s.contains(dir.to_str().unwrap())
            );
            Ok(())
        })?);
        Ok(())
    }
}
