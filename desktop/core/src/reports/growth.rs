use super::control;
use crate::Result;
use rusqlite::OptionalExtension;
use std::path::Path;

#[derive(Clone, serde::Serialize, Debug, PartialEq)]
pub struct Growth {
    pub scan: i64,
    pub previous: i64,
    pub elapsed: i64,
    pub bytes: u64,
    pub level: u8,
}

fn level(before: u64, added: u64, threshold: u32) -> u8 {
    if threshold == 0 {
        return 0;
    }
    const G: u64 = 1 << 30;
    if added >= u64::from(threshold.max(100)) * G {
        3
    } else if added >= u64::from(threshold) * G {
        2
    } else if threshold == 30 && added >= 10 * G && u128::from(added) * 10 >= u128::from(before) * 3
    {
        1
    } else {
        0
    }
}

// Use the same policy and valid baseline as the inventory comparison.
// A missing delta means that the underlying index was not comparable.
pub fn growth(dir: &Path, scan: i64) -> Result<Option<Growth>> {
    growth_with_threshold(dir, scan, 30)
}
pub fn growth_with_threshold(dir: &Path, scan: i64, threshold: u32) -> Result<Option<Growth>> {
    let c = control(dir)?;
    let pair = c
        .query_row(
            "WITH valid AS (
           SELECT id,started,bytes,scope,delta FROM scans
           JOIN baselines USING(id) JOIN scan_policy USING(id)
           WHERE status='complete' AND policy=3 AND errors=0 AND offline=0 AND links=0
         )
         SELECT a.id, b.started-a.started, a.bytes, b.bytes-a.bytes, b.delta
         FROM valid a JOIN valid b ON a.scope=b.scope
         WHERE b.id=?1 AND a.id<b.id AND b.delta>0
         ORDER BY a.id DESC LIMIT 1",
            [scan],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, u64>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, i64>(4)?,
                ))
            },
        )
        .optional()?;
    let Some((previous, elapsed, before, delta, verified)) = pair else {
        return Ok(None);
    };
    if elapsed <= 0 || delta != verified {
        return Ok(None);
    }
    let bytes = delta as u64;
    let level = level(before, bytes, threshold);
    Ok((level > 0).then_some(Growth {
        scan,
        previous,
        elapsed,
        bytes,
        level,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    const G: u64 = 1 << 30;
    #[test]
    fn growth_thresholds() {
        assert_eq!(level(0, 200 * G, 0), 0);
        assert_eq!(level(0, 100 * G, 200), 0);
        assert_eq!(level(0, 200 * G, 200), 3);
        assert_eq!(level(0, 9 * G, 30), 0);
        assert_eq!(level(50 * G, 15 * G - 1, 30), 0);
        assert_eq!(level(50 * G, 15 * G, 30), 1);
        assert_eq!(level(800 * G, 30 * G, 30), 2);
        assert_eq!(level(800 * G, 100 * G, 30), 3);
    }
    #[test]
    fn only_verified_same_scope_reports_actual_elapsed_time() -> Result<()> {
        let d = tempfile::tempdir()?;
        let p = d.path();
        let db = control(p)?;
        for (id, scope, status, bytes) in [
            (1, 1, "complete", 20),
            (2, 2, "complete", 5),
            (3, 1, "partial", 9),
            (4, 1, "complete", 120),
        ] {
            db.execute(
                "INSERT INTO scans(id,status,started,bytes) VALUES(?,?,?,?)",
                rusqlite::params![id, status, id * 86400, bytes * G],
            )?;
            db.execute("INSERT INTO scan_policy VALUES(?,3)", [id])?;
            db.execute(
                "INSERT INTO baselines(id,scope,delta) VALUES(?,?,?)",
                rusqlite::params![id, [scope as u8; 32], 100 * G],
            )?;
        }
        for id in 1..4 {
            assert_eq!(growth(p, id)?, None)
        }
        let alert = growth(p, 4)?.unwrap();
        assert_eq!((alert.previous, alert.level, alert.elapsed), (1, 3, 259200));
        db.execute("UPDATE baselines SET delta=NULL WHERE id=4", [])?;
        assert_eq!(growth(p, 4)?, None);
        Ok(())
    }
}
