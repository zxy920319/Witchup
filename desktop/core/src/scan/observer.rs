//! Window-local, renewable only by another native selection. No session discovery or remote grants.
pub mod home;
pub mod report;
use super::*;
use serde::Serialize;
use std::time::{Duration, Instant};
#[derive(Serialize, Clone)]
pub struct Choice {
    pub token: String,
    pub name: String,
}
struct Target {
    choice: Choice,
    name: String,
    rev: projects::Revision,
    root: [u8; 16],
}
pub struct Menu {
    targets: Vec<Target>,
    expires: Instant,
}
pub struct Watch {
    target: Target,
    grant: Grant,
    expires: Instant,
    last: Option<i64>,
    report: Option<report::Report>,
}
#[derive(Serialize)]
pub struct Reading {
    pub project: String,
    pub scan: i64,
    pub at: i64,
    pub files: u64,
    pub bytes: u64,
    pub partial: bool,
    pub change: Option<i64>,
    pub ttl: u64,
    pub report: Option<report::Report>,
}
fn check(dir: &Path, target: &Target) -> Result<()> {
    if !projects::list(dir)?.iter().any(|p| {
        !p.archived
            && p.id == target.rev.id
            && p.version == target.rev.version
            && p.root == target.root
    }) || !saved::list(dir)?
        .iter()
        .any(|r| r.id == target.root && r.label.is_some())
    {
        return Err("registration changed".into());
    }
    Ok(())
}
impl Menu {
    pub fn open(dir: &Path) -> Result<Self> {
        let c = control(dir)?;
        let mut targets = Vec::new();
        for p in projects::list(dir)?.into_iter().filter(|p| !p.archived) {
            let choice = Choice {
                token: c.query_row("SELECT lower(hex(randomblob(32)))", [], |r| r.get(0))?,
                name: p.label(),
            };
            targets.push(Target {
                choice,
                name: p.name,
                rev: projects::Revision {
                    id: p.id,
                    version: p.version,
                },
                root: p.root,
            });
        }
        Ok(Self {
            targets,
            expires: Instant::now() + Duration::from_secs(120),
        })
    }
    pub fn list(&self) -> Vec<Choice> {
        self.targets.iter().map(|t| t.choice.clone()).collect()
    }
    pub fn select(
        self,
        dir: &Path,
        token: &str,
        approve: impl FnOnce(&str, &str) -> bool,
    ) -> Result<Watch> {
        self.select_report(dir, token, None, approve)
    }
    pub fn select_report(
        self,
        dir: &Path,
        token: &str,
        report: Option<report::Report>,
        approve: impl FnOnce(&str, &str) -> bool,
    ) -> Result<Watch> {
        if Instant::now() >= self.expires {
            return Err("expired".into());
        }
        let target = self
            .targets
            .into_iter()
            .find(|t| t.choice.token == token)
            .ok_or("unknown target")?;
        check(dir, &target)?;
        let grant = saved::authorize(dir, target.root, false, |path| {
            approve(&target.choice.name, path)
        })?;
        check(dir, &target)?;
        Ok(Watch {
            target,
            grant,
            expires: Instant::now() + Duration::from_secs(120),
            last: None,
            report,
        })
    }
}
impl Drop for Watch {
    fn drop(&mut self) {
        self.grant.revoke()
    }
}
impl Watch {
    pub fn poll(
        &mut self,
        dir: &Path,
        token: &str,
        live: impl Fn() -> bool,
    ) -> Result<Option<Reading>> {
        let result = self.read(dir, token, live);
        if result.is_err() {
            self.grant.revoke();
            self.expires = Instant::now();
        }
        result
    }
    fn read(
        &mut self,
        dir: &Path,
        token: &str,
        live: impl Fn() -> bool,
    ) -> Result<Option<Reading>> {
        let valid = || -> Result<()> {
            if !self.grant.active()
                || !live()
                || self.target.choice.token != token
                || Instant::now() >= self.expires
            {
                return Err("expired".into());
            }
            check(dir, &self.target)?;
            self.grant.check_root()
        };
        valid()?;
        let c = control(dir)?;
        let mut row:Reading=c.query_row("SELECT id,started,files,bytes,status='partial' OR errors>0 OR offline>0,delta FROM scans JOIN baselines USING(id) JOIN scan_policy USING(id) WHERE scope=? AND policy=3 AND status IN ('complete','partial') ORDER BY id DESC LIMIT 1",[self.grant.scope()?],|r|Ok(Reading{project:self.target.choice.name.clone(),scan:r.get(0)?,at:r.get(1)?,files:r.get(2)?,bytes:r.get(3)?,partial:r.get(4)?,change:r.get(5)?,ttl:0,report:None}))?;
        valid()?;
        row.ttl = self
            .expires
            .saturating_duration_since(Instant::now())
            .as_secs();
        if row.ttl == 0 || !live() {
            return Err("expired".into());
        }
        if self.last == Some(row.scan) {
            return Ok(None);
        }
        if let Some(report) = self.report.take() {
            if !report.matches(&self.target.name, &row) {
                return Err("report mismatch".into());
            }
            row.report = Some(report);
        }
        self.last = Some(row.scan);
        Ok(Some(row))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn same_name_different_roots() -> Result<()> {
        let d = tempfile::tempdir()?;
        let dir = d.path();
        let a = tempfile::tempdir()?;
        let b = tempfile::tempdir()?;
        let c = control(dir)?;
        for (i, p) in [(1, a.path()), (2, b.path())] {
            let root = saved::remember(dir, p)?;
            projects::update(dir, None, Some(("same".into(), root)), |_, _| true)?;
            assert!(projects::update(dir, None, Some(("SAME".into(), root)), |_, _| true).is_err());
            c.execute(
                "INSERT INTO scans(id,status,files,bytes) VALUES(?,'complete',?,1)",
                [i, i],
            )?;
            c.execute("INSERT INTO scan_policy VALUES(?,3)", [i])?;
            let scope = saved::authorize(dir, root, false, |_| true)?.scope()?;
            c.execute(
                "INSERT INTO baselines(id,scope) VALUES(?,?)",
                rusqlite::params![i, scope],
            )?;
        }
        let items = projects::list(dir)?;
        assert_eq!(items.len(), 2);
        assert_ne!(items[0].label(), items[1].label());
        for p in items {
            let m = Menu::open(dir)?;
            let token = m
                .list()
                .into_iter()
                .find(|x| x.name == p.label())
                .unwrap()
                .token;
            let path = saved::list(dir)?
                .into_iter()
                .find(|x| x.id == p.root)
                .unwrap()
                .label
                .unwrap();
            let expected = if path.ends_with(a.path().file_name().unwrap().to_str().unwrap()) {
                1
            } else {
                2
            };
            let mut w = m.select(dir, &token, |name, target| {
                name == p.label() && target == path
            })?;
            assert_eq!(w.poll(dir, &token, || true)?.unwrap().files, expected);
        }
        Ok(())
    }
    #[test]
    fn scoped_subscription() -> Result<()> {
        let state = tempfile::tempdir()?;
        let dir = state.path();
        let root = tempfile::tempdir()?;
        let first = saved::remember(dir, root.path())?;
        let p = projects::update(dir, None, Some(("alpha".into(), first)), |_, _| true)?;
        let menu = Menu::open(dir)?;
        let token = menu.list()[0].token.clone();
        assert!(menu.select(dir, "../", |_, _| panic!()).is_err());
        let menu = Menu::open(dir)?;
        assert_ne!(menu.list()[0].token, token);
        let token = menu.list()[0].token.clone();
        assert!(menu.select(dir, &token, |_, _| false).is_err());
        let start = || -> Result<_> {
            let m = Menu::open(dir)?;
            let token = m.list()[0].token.clone();
            let w = m.select(dir, &token, |_, _| true)?;
            Ok((w, token))
        };
        let (mut w, token) = start()?;
        let c = control(dir)?;
        c.execute_batch("INSERT INTO scans(id,status,files,bytes) VALUES(1,'complete',12,120),(2,'complete',17,170); INSERT INTO scan_policy VALUES(1,3),(2,3); INSERT INTO baselines(id,scope) VALUES(2,zeroblob(32))")?;
        c.execute(
            "INSERT INTO baselines(id,scope) VALUES(1,?)",
            [w.grant.scope()?],
        )?;
        let compare = |raw: &str| -> Result<_> {
            let m = Menu::open(dir)?;
            let token = m.list()[0].token.clone();
            let mut watch =
                m.select_report(dir, &token, Some(report::Report::parse(raw)?), |_, _| true)?;
            watch.poll(dir, &token, || true)
        };
        let raw = report::tests::SAMPLE;
        let projected = compare(raw)?.unwrap().report.unwrap();
        assert_eq!(
            serde_json::to_value(projected)?,
            serde_json::from_str::<serde_json::Value>(raw)?
        );
        for bad in [
            raw.replace("alpha", "beta"),
            raw.replace("120", "121"),
            raw.replace("false", "true"),
            raw.replace("12,", "13,"),
        ] {
            assert!(compare(&bad).is_err());
        }
        let calls = std::cell::Cell::new(0);
        assert!(
            w.poll(dir, &token, || {
                calls.set(calls.get() + 1);
                calls.get() < 2
            })
            .is_err()
        );
        assert!(w.poll(dir, &token, || true).is_err());
        assert!(!w.grant.active());
        let (mut w, token) = start()?;
        let row = w.poll(dir, &token, || true)?.unwrap();
        assert_eq!((row.scan, row.files, row.bytes), (1, 12, 120));
        assert!(!serde_json::to_string(&row)?.contains(root.path().to_str().unwrap()));
        assert!(w.poll(dir, &token, || true)?.is_none());
        w.expires = Instant::now();
        assert!(w.poll(dir, &token, || true).is_err());
        let (mut w, old) = start()?;
        assert!(w.poll(dir, &token, || true).is_err());
        assert!(w.poll(dir, &old, || true).is_err());
        let (mut w, old) = start()?;
        projects::update(
            dir,
            Some(projects::Revision {
                id: p.id,
                version: p.version,
            }),
            None,
            |_, _| true,
        )?;
        projects::update(dir, None, Some(("alpha".into(), first)), |_, _| true)?;
        assert!(w.poll(dir, &old, || true).is_err());
        let (mut w, token) = start()?;
        saved::forget(dir, first)?;
        assert!(w.poll(dir, &token, || true).is_err());
        Ok(())
    }
}
