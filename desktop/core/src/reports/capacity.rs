use super::db;
use crate::{Result, saved::disks};
use rusqlite::params;
use std::path::Path;

pub const CAPACITY_INTERVAL: u64 = 3600;
const HOUR: i64 = CAPACITY_INTERVAL as i64;
const DAY: i64 = 24 * HOUR;
const G: u64 = 1 << 30;

#[derive(Debug, PartialEq)]
pub enum Capacity {
    Clear,
    Suppressed,
    Notice(String),
}

pub fn capacity(dir: &Path, now: i64, limit: u32, delta: u32) -> Result<(Capacity, u64)> {
    check(dir, now, limit, delta, || disks::list(dir))
}

fn check(
    dir: &Path,
    now: i64,
    limit: u32,
    delta: u32,
    probe: impl FnOnce() -> Vec<disks::Disk>,
) -> Result<(Capacity, u64)> {
    if limit == 0 || delta == 0 {
        return Err("invalid threshold".into());
    }
    let mut c = db(dir)?;
    let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    // Remove expired pre-upgrade C: samples without treating a letter as a volume identity.
    if tx.table_exists(None, "disk_samples")? {
        tx.execute(
            "DELETE FROM disk_samples WHERE t<?1 OR t>?2",
            params![now - DAY, now],
        )?;
    }
    tx.execute(
        "DELETE FROM volume_samples WHERE t<?1 OR t>?2",
        params![now - DAY, now],
    )?;
    let last: Option<i64> = tx.query_row("SELECT max(t) FROM volume_samples", [], |r| r.get(0))?;
    if let Some(t) = last.filter(|t| now - t < HOUR) {
        tx.commit()?;
        return Ok((Capacity::Suppressed, (t + HOUR) as u64));
    }
    let disks = probe();
    if disks.is_empty() {
        return Err("no readable fixed drives".into());
    }
    let mut notes = Vec::new();
    let mut fresh = false;
    for disk in disks {
        let (peak,previous,prior_level):(Option<u64>,Option<u64>,u8)=tx.query_row(
            "SELECT max(free),max(CASE WHEN t>=?2 THEN free END),coalesce(max(CASE WHEN t>?3 THEN level END),0)
             FROM volume_samples WHERE volume=?1",
            params![disk.token, now-HOUR-60, now-DAY],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
        let free = disk.free;
        let mut reasons = Vec::new();
        let mut level = 0;
        if free < u64::from(limit) * G {
            level = if free < 5 * G {
                4
            } else if free < 10 * G {
                3
            } else {
                2
            };
            reasons.push(format!(
                "剩余 {:.1} GiB，低于 {limit} GiB",
                free as f64 / G as f64
            ));
        }
        if limit == 20 && free >= 20 * G && free < 50 * G {
            level = 1;
            reasons.push("可用空间低于 50 GiB".to_owned());
        }
        // Allow one minute of timer jitter, never report sleep gaps as a one-hour drop.
        if previous.is_some_and(|x| x.saturating_sub(free) >= 30 * G) {
            level = level.max(2);
            reasons.push("约一小时减少至少 30 GiB".to_owned());
        }
        let drop = peak.unwrap_or(free).saturating_sub(free);
        if drop >= u64::from(delta) * G {
            level = level.max(if drop >= 100 * G { 3 } else { 2 });
            reasons.push(format!("24 小时内减少 {:.1} GiB", drop as f64 / G as f64));
        }
        let send = level > prior_level;
        if level > 0 {
            fresh |= send;
            let severity = match level {
                4 => "紧急",
                3 => "严重",
                1 => "值得关注",
                _ => "提醒",
            };
            notes.push(format!(
                "{} 盘{severity} · {}",
                disk.letter,
                reasons.join("，")
            ));
        }
        tx.execute(
            "INSERT INTO volume_samples VALUES(?,?,?,?)",
            params![disk.token, now, free, if send { level } else { 0 }],
        )?;
    }
    tx.commit()?;
    let state = if notes.is_empty() {
        Capacity::Clear
    } else if fresh {
        Capacity::Notice(notes.join("；"))
    } else {
        Capacity::Suppressed
    };
    Ok((state, (now + HOUR) as u64))
}

#[cfg(test)]
mod tests {
    use super::*;
    use Capacity::*;
    fn disk(letter: char, token: &str, gib: u64) -> disks::Disk {
        disks::Disk {
            letter,
            token: token.into(),
            total: 500 * G,
            free: gib * G,
        }
    }
    fn sample(p: &Path, t: i64, free: u64) -> Capacity {
        check(p, t, 20, 50, || vec![disk('D', "vol", free)])
            .unwrap()
            .0
    }
    #[test]
    fn hourly_gate_survives_reopen_and_allows_escalation() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path();
        assert_eq!(sample(p, 0, 140), Clear);
        for t in [600, 3599] {
            assert_eq!(
                check(p, t, 20, 50, || panic!("early probe")).unwrap(),
                (Suppressed, 3600)
            );
        }
        assert!(matches!(sample(p,HOUR,110),Notice(s) if s.contains("约一小时")));
        assert_eq!(sample(p, 2 * HOUR, 80), Suppressed);
        assert!(matches!(sample(p,3*HOUR,40),Notice(s) if s.contains("严重")));
        assert!(matches!(sample(p,4*HOUR,4),Notice(s) if s.contains("紧急")));
        assert_eq!(sample(p, 5 * HOUR, 150), Clear);
    }
    #[test]
    fn exact_day_expiry_sleep_and_custom_limits() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path();
        assert!(check(p, 0, 0, 3, Vec::new).is_err());
        assert_eq!(sample(p, 0, 120), Clear);
        assert_eq!(sample(p, 3 * HOUR, 85), Clear);
        assert!(
            matches!(sample(p,DAY,70),Notice(s) if s.contains("24 小时")&&!s.contains("约一小时"))
        );
        assert_eq!(sample(p, DAY + HOUR, 70), Clear);
        assert!(
            matches!(check(p,2*DAY,110,3,||vec![disk('D',"vol",67)]).unwrap().0,Notice(s) if s.contains("110 GiB")&&s.contains("3.0 GiB"))
        );
    }
    #[test]
    fn low_space_escalates_without_waiting_a_day() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path();
        assert_eq!(sample(p, 0, 50), Clear);
        assert!(matches!(sample(p,HOUR,49),Notice(s) if s.contains("值得关注")));
        assert!(matches!(sample(p,2*HOUR,19),Notice(s) if s.contains("低于 20")));
        assert!(matches!(sample(p,3*HOUR,9),Notice(s) if s.contains("严重")));
        assert!(matches!(sample(p,4*HOUR,4),Notice(s) if s.contains("紧急")));
    }
    #[test]
    fn volume_identity_merge_and_cooldown() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path();
        assert_eq!(sample(p, 0, 450), Clear);
        assert_eq!(
            check(p, HOUR, 20, 50, || vec![disk('D', "other", 100)])
                .unwrap()
                .0,
            Clear
        );
        let run = |t| {
            check(p, t, 20, 50, || {
                vec![disk('D', "other", 19), disk('E', "third", 15)]
            })
            .unwrap()
            .0
        };
        assert!(matches!(run(2*HOUR),Notice(s) if s.contains("D 盘")&&s.contains("E 盘")));
        assert_eq!(run(3 * HOUR), Suppressed);
        assert!(matches!(run(2 * HOUR + DAY), Notice(_)));
    }
}
