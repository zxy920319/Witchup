use super::{db, plan::Volume};
use crate::{Result, saved::disks};
use rusqlite::{OptionalExtension, params};
use std::path::Path;

pub const CAPACITY_INTERVAL: u64 = 3600;
const HOUR: i64 = CAPACITY_INTERVAL as i64;
const DAY: i64 = 24 * HOUR;
const G: u64 = 1 << 30;

#[derive(Debug, PartialEq)]
pub enum Capacity {
    Clear,
    Suppressed,
    Notice(String, u8, Vec<char>),
}

pub fn capacity(
    dir: &Path,
    now: i64,
    limit: u32,
    delta: u32,
    volumes: &[Volume],
) -> Result<(Capacity, u64)> {
    check(dir, now, limit, delta, volumes, || disks::list(dir))
}

fn check(
    dir: &Path,
    now: i64,
    limit: u32,
    delta: u32,
    volumes: &[Volume],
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
    let mut highest = 0;
    let mut affected = Vec::new();
    for disk in disks {
        let (peak,previous,prior_level):(Option<u64>,Option<u64>,u8)=tx.query_row(
            "SELECT max(free),max(CASE WHEN t>=?2 THEN free END),coalesce(max(CASE WHEN t>?3 THEN level END),0)
             FROM volume_samples WHERE volume=?1",
            params![disk.token, now-HOUR-60, now-DAY],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
        let (limit, delta, rapid) = volumes
            .iter()
            .find(|r| r.letter == disk.letter)
            .map_or((limit, delta, 30), |v| (v.limit, v.delta, v.rapid));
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
        if previous.is_some_and(|x| x.saturating_sub(free) >= u64::from(rapid) * G) {
            level = level.max(2);
            reasons.push(format!("约一小时减少至少 {rapid} GiB"));
        }
        let drop = peak.unwrap_or(free).saturating_sub(free);
        if drop >= u64::from(delta) * G {
            level = level.max(if drop >= 100 * G { 3 } else { 2 });
            reasons.push(format!("24 小时内减少 {:.1} GiB", drop as f64 / G as f64));
        }
        // Require samples spanning most of a day. Avoid extrapolating short bursts.
        let first:Option<(i64,u64)>=tx.query_row("SELECT t,free FROM volume_samples WHERE volume=?1 AND (SELECT count(*) FROM volume_samples WHERE volume=?1)>=18 ORDER BY t LIMIT 1",[&disk.token],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
        if let Some((t, start)) = first
            && now - t >= 20 * HOUR
            && start > free
            && u128::from(start - free) * 7 * DAY as u128 >= u128::from(free) * (now - t) as u128
        {
            level = level.max(2);
            reasons.push("按近一天变化估算，7 天内可能用尽".into());
        }
        let send = level > prior_level;
        if level > 0 {
            if send {
                highest = highest.max(level);
                affected.push(disk.letter);
            }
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
    } else if highest > 0 {
        Capacity::Notice(notes.join("；"), highest, affected)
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
        check(p, t, 20, 50, &[], || vec![disk('D', "vol", free)])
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
                check(p, t, 20, 50, &[], || panic!("early probe")).unwrap(),
                (Suppressed, 3600)
            );
        }
        assert!(matches!(sample(p,HOUR,110),Notice(s,..) if s.contains("约一小时")));
        assert_eq!(sample(p, 2 * HOUR, 80), Suppressed);
        assert!(matches!(sample(p,3*HOUR,40),Notice(s,..) if s.contains("严重")));
        assert!(matches!(sample(p,4*HOUR,4),Notice(s,..) if s.contains("紧急")));
        assert_eq!(sample(p, 5 * HOUR, 150), Clear);
    }
    #[test]
    fn exact_day_expiry_sleep_and_custom_limits() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path();
        assert!(check(p, 0, 0, 3, &[], Vec::new).is_err());
        assert_eq!(sample(p, 0, 120), Clear);
        assert_eq!(sample(p, 3 * HOUR, 85), Clear);
        assert!(
            matches!(sample(p,DAY,70),Notice(s,..) if s.contains("24 小时")&&!s.contains("约一小时"))
        );
        assert_eq!(sample(p, DAY + HOUR, 70), Clear);
        assert!(
            matches!(check(p,2*DAY,110,3,&[],||vec![disk('D',"vol",67)]).unwrap().0,Notice(s,..) if s.contains("110 GiB")&&s.contains("3.0 GiB"))
        );
    }
    #[test]
    fn overrides_are_per_drive_and_forecasts_need_dense_history() {
        let d = tempfile::tempdir().unwrap();
        let rules = [Volume {
            letter: 'D',
            limit: 12,
            delta: 80,
            rapid: 5,
        }];
        let run = |t, n| {
            check(d.path(), t, 20, 50, &rules, || {
                vec![disk('C', "a", n), disk('D', "b", n)]
            })
            .unwrap()
            .0
        };
        assert_eq!(run(0, 150), Clear);
        assert!(matches!(run(HOUR,145),Notice(s,2,drives) if drives==['D'] && !s.contains("C 盘")));
        let other = tempfile::tempdir().unwrap();
        for hour in 0..20 {
            assert_eq!(sample(other.path(), hour * HOUR, 150 - hour as u64), Clear);
        }
        assert!(matches!(sample(other.path(),20*HOUR,130),Notice(s,..) if s.contains("7 天内")));
    }
    #[test]
    fn low_space_escalates_without_waiting_a_day() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path();
        assert_eq!(sample(p, 0, 50), Clear);
        assert!(matches!(sample(p,HOUR,49),Notice(s,..) if s.contains("值得关注")));
        assert!(matches!(sample(p,2*HOUR,19),Notice(s,..) if s.contains("低于 20")));
        assert!(matches!(sample(p,3*HOUR,9),Notice(s,..) if s.contains("严重")));
        assert!(matches!(sample(p,4*HOUR,4),Notice(s,..) if s.contains("紧急")));
    }
    #[test]
    fn volume_identity_merge_and_cooldown() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path();
        assert_eq!(sample(p, 0, 450), Clear);
        assert_eq!(
            check(p, HOUR, 20, 50, &[], || vec![disk('D', "other", 100)])
                .unwrap()
                .0,
            Clear
        );
        let run = |t| {
            check(p, t, 20, 50, &[], || {
                vec![disk('D', "other", 19), disk('E', "third", 15)]
            })
            .unwrap()
            .0
        };
        assert!(matches!(run(2*HOUR),Notice(s,..) if s.contains("D 盘")&&s.contains("E 盘")));
        assert_eq!(run(3 * HOUR), Suppressed);
        assert!(matches!(run(2 * HOUR + DAY), Notice(..)));
    }
}
