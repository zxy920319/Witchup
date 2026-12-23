//! Explicit consent is independent of remembered folders. No live handles are persisted.
use crate::{Result, coordinator::local_data, saved, store::control};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::path::Path;
pub type Id = [u8; 16];
pub const DAY: i64 = 86400;
const KEY: [u8; 32] = *b"WuMode:patrol:authorization:v001";

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub id: Id,
    /// Zero means history only.
    pub threshold: u32,
}
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Volume {
    pub letter: char,
    pub limit: u32,
    pub delta: u32,
    pub rapid: u32,
}
#[derive(Default, Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub roots: Vec<Rule>,
    pub volumes: Vec<Volume>,
    pub alerts: bool,
    pub limit: u32,
    pub delta: u32,
    pub persistent: bool,
    pub since: i64,
    #[serde(default)]
    pub hour: u8,
    #[serde(default)]
    pub worktrees: Vec<crate::worktrees::patrol::Policy>,
    // Directory-only consent never authorizes local branch deletion.
    #[serde(default, rename="recycle", alias="recycle_verified", alias="recycle_local_merged", skip_serializing)]
    pub legacy_recycle: bool,
    #[serde(default,rename="workspace_recycle_v1")]
    pub recycle: bool,
}
impl Config {
    pub fn enabled(&self) -> bool {
        self.alerts || !self.roots.is_empty()
    }
    pub fn validate(&self) -> Result<()> {
        if !self.enabled()
            || self.roots.len() > saved::MAX_CHOICES
            || self.volumes.len() > 26
            || self.limit == 0
            || self.delta == 0
            || self.since < 0
            || self.hour > 23
            || self
                .roots
                .iter()
                .enumerate()
                .any(|(i, r)| self.roots[..i].iter().any(|x| x.id == r.id))
            || self.volumes.iter().enumerate().any(|(i, r)| {
                !r.letter.is_ascii_uppercase()
                    || r.limit == 0
                    || r.delta == 0
                    || r.rapid == 0
                    || self.volumes[..i].iter().any(|x| x.letter == r.letter)
            })
        {
            return Err("invalid patrol rules".into());
        }
        Ok(())
    }
}
fn store(dir: &Path) -> Result<rusqlite::Connection> {
    let c = control(dir)?;
    c.execute_batch("CREATE TABLE IF NOT EXISTS patrol_consent(slot INTEGER PRIMARY KEY CHECK(slot=1), sealed BLOB NOT NULL);
    CREATE TABLE IF NOT EXISTS patrol_ack(root BLOB PRIMARY KEY, through_id INTEGER NOT NULL);")?;
    Ok(c)
}
pub fn persist(dir: &Path, config: Option<&Config>) -> Result<()> {
    let c = store(dir)?;
    if let Some(cfg) = config.filter(|c| c.persistent) {
        cfg.validate()?;
        let bytes = local_data(KEY, &serde_json::to_vec(cfg)?, true)?;
        c.execute("INSERT OR REPLACE INTO patrol_consent VALUES(1,?)", [bytes])?;
    } else {
        c.execute("DELETE FROM patrol_consent", [])?;
    }
    Ok(())
}
pub fn restore(dir: &Path) -> Result<Option<Config>> {
    let c = store(dir)?;
    let Some(bytes) = c
        .query_row(
            "SELECT sealed FROM patrol_consent WHERE slot=1 AND length(sealed)<=131072",
            [],
            |r| r.get::<_, Vec<u8>>(0),
        )
        .optional()?
    else {
        return Ok(None);
    };
    let mut cfg: Config = serde_json::from_slice(&local_data(KEY, &bytes, false)?)?;
    cfg.validate()?;
    if !cfg.persistent {
        return Err("not persistent".into());
    }
    // A previous per-repository opt-in must never authorize all saved folders.
    if cfg.legacy_recycle || !cfg.worktrees.is_empty() {
        cfg.legacy_recycle=false;
        cfg.worktrees.clear();
        cfg.recycle=false;
    }
    let had_roots = !cfg.roots.is_empty();
    let choices = saved::list(dir)?;
    cfg.roots
        .retain(|rule| choices.iter().any(|c| c.id == rule.id && c.label.is_some()));
    if had_roots && cfg.roots.is_empty() {
        return Ok(None);
    }
    Ok(cfg.enabled().then_some(cfg))
}
pub fn acknowledge(dir: &Path, roots: &[Id]) -> Result<()> {
    let mut c = store(dir)?;
    let tx = c.transaction()?;
    for id in roots {
        tx.execute(
            "INSERT OR REPLACE INTO patrol_ack SELECT ?1,coalesce(max(id),0) FROM scans",
            [id],
        )?;
    }
    tx.commit()?;
    Ok(())
}
/// A complete manual scan can satisfy the schedule, including after a restart.
pub fn last_success(dir: &Path, id: Id, now: i64) -> Result<Option<i64>> {
    let scope = saved::saved_scope(dir, id)?;
    Ok(control(dir)?.query_row(
        "SELECT max(started) FROM scans JOIN baselines USING(id) JOIN scan_policy USING(id)
        WHERE scope=? AND policy=3 AND status='complete' AND errors=0 AND offline=0 AND started<=?",
        params![scope, now],
        |r| r.get(0),
    )?)
}
pub fn trend(dir: &Path, id: Id, scan: i64) -> Result<Option<String>> {
    let scope = saved::saved_scope(dir, id)?;
    let c = store(dir)?;
    let ack: i64 = c.query_row(
        "SELECT coalesce((SELECT through_id FROM patrol_ack WHERE root=?),0)",
        [id],
        |r| r.get(0),
    )?;
    for (days, limit) in [(7, 50), (30, 100)] {
        let change:Option<i64>=c.query_row("WITH valid AS (SELECT id,bytes,started FROM scans JOIN baselines USING(id) JOIN scan_policy USING(id)
        WHERE status='complete' AND policy=3 AND errors=0 AND links=0 AND offline=0 AND scope=?1)
        SELECT b.bytes-a.bytes FROM valid a,valid b WHERE b.id=?2 AND a.id>=?3 AND b.started-a.started BETWEEN ?4 AND ?4+86400 ORDER BY a.started DESC LIMIT 1",
        params![scope,scan,ack,days*DAY],|r|r.get(0)).optional()?;
        if let Some(n) = change.filter(|n| *n > limit * (1i64 << 30)) {
            return Ok(Some(format!(
                "约 {days} 天增长 {:.1} GiB",
                n as f64 / 1073741824.
            )));
        }
    }
    Ok(None)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn consent_is_explicit_and_removal_cannot_reauthorize() -> Result<()> {
        let d = tempfile::tempdir()?;
        let p = d.path();
        let other = tempfile::tempdir()?;
        let id = saved::remember(p, other.path())?;
        let mut cfg = Config {
            roots: vec![Rule { id, threshold: 30 }],
            alerts: true,
            limit: 20,
            delta: 50,
            ..Default::default()
        };
        persist(p, Some(&cfg))?;
        assert!(restore(p)?.is_none());
        cfg.persistent = true;
        persist(p, Some(&cfg))?;
        assert_eq!(restore(p)?, Some(cfg.clone()));
        let scope = saved::saved_scope(p, id)?;
        let c = control(p)?;
        for (i, t, bytes) in [(1, 0, 1i64), (2, 7 * DAY, 60)] {
            c.execute(
                "INSERT INTO scans(id,status,started,bytes) VALUES(?,'complete',?,?)",
                params![i, t, bytes << 30],
            )?;
            c.execute("INSERT INTO scan_policy VALUES(?,3)", [i])?;
            c.execute(
                "INSERT INTO baselines(id,scope) VALUES(?,?)",
                params![i, scope],
            )?;
        }
        assert_eq!(last_success(p, id, 8 * DAY)?, Some(7 * DAY));
        assert!(trend(p, id, 2)?.is_some());
        acknowledge(p, &[id])?;
        assert!(trend(p, id, 2)?.is_none());
        saved::forget(p, id)?;
        assert!(restore(p)?.is_none());
        persist(p, None)?;
        assert!(restore(p)?.is_none());
        Ok(())
    }
}
