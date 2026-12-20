use super::*;
use crate::tools::bridge::Binding;
use std::collections::HashSet;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    plan: String,
    session: [u8; 16],
    recipient: Option<[u8; 16]>,
    handoff: Option<[u8; 16]>,
}
#[derive(Clone)]
pub struct BatchTask {
    plan: Schedule,
    agent: Binding,
    reviewed: Option<crate::tools::bridge::Dependencies>,
    recipient: Option<(String, String)>,
}
impl BatchTask {
    pub fn parse(bytes: &[u8]) -> Result<Vec<Self>> {
        if bytes.len() > 65536 {
            return Err("oversized batch".into());
        }
        crate::unique::check(bytes).map_err(|_| "ambiguous batch")?;
        let input: Vec<Envelope> = serde_json::from_slice(bytes)?;
        if !(1..=8).contains(&input.len()) {
            return Err("invalid queue".into());
        }
        let mut requests = HashSet::new();
        let mut executions = HashSet::new();
        let mut tickets = HashSet::new();
        let mut trees = HashSet::new();
        let mut tasks = Vec::new();
        for e in input {
            let plan = Schedule::parse(format!("-\n{}", e.plan).as_bytes())?;
            let p = Plan::parse(&plan.bytes)?;
            let t = p.target;
            if e.session == [0; 16]
                || !requests.insert(p.request)
                || !requests.insert(p.approval)
                || !executions.insert(t.execution)
                || !tickets.insert(t.ticket)
                || !trees.insert(p.worktree)
                || text_tool(p.capability).is_none()
            {
                return Err("unsupported or overlapping plan".into());
            }
            let agent = Binding::parse(&serde_json::to_vec(&serde_json::json!({
                "device_id": uuid(t.device),
                "project_id": plan.project,
                "ticket_id": plan.ticket,
                "session_id": uuid(e.session),
                "execution_id": plan.execution,
                "snapshot_id": uuid(t.snapshot),
                "row_version": t.revision
            }))?)?;
            let recipient = match (e.recipient, e.handoff) {
                (None, None) => None,
                (Some(r), Some(k))
                    if r != e.session && r != [0; 16] && k != [0; 16] && requests.insert(k) =>
                {
                    Some((uuid(r), uuid(k)))
                }
                _ => return Err("invalid recipient".into()),
            };
            tasks.push(Self {
                plan,
                agent,
                reviewed: None,
                recipient,
            });
        }
        Ok(tasks)
    }
    pub fn summary(&self) -> &Schedule {
        &self.plan
    }
    pub fn recipient(&self) -> Option<&str> {
        self.recipient.as_ref().map(|r| r.0.as_str())
    }
    pub fn check(&mut self) -> Result<usize> {
        self.reviewed = None;
        let results = self.agent.results()?;
        let count = results.len();
        self.reviewed = Some(results);
        Ok(count)
    }
    fn recheck(&self) -> Result<()> {
        let expected = self.reviewed.as_ref().ok_or("not reviewed")?;
        if &self.agent.results()? != expected {
            return Err("dependency results changed".into());
        }
        Ok(())
    }
    /// None means no delivery was attempted. Never infer this after contacting
    /// the lease endpoint, even if a transport error looks like cancellation.
    pub fn execute(&self, dir: &Path, ui: &impl Controls) -> Result<Option<Phase>> {
        if ui.cancelled() || self.recheck().is_err() || ui.cancelled() {
            return Ok(None);
        }
        run_checked(dir, &self.plan.bytes, ui, None, || self.recheck()).map(Some)
    }
    pub fn reconcile_stop(&self, dir: &Path) -> Result<Phase> {
        sync_stop(dir, &self.plan.bytes)
    }
    pub fn transfer(&self, dir: &Path) -> Result<()> {
        let (recipient, id) = self.recipient.as_ref().ok_or("no recipient")?;
        let desktop = Desktop::open(dir, self.plan.target)?;
        let ledger = Ledger::open(dir)?;
        let req = desktop.recovery_request(&ledger)?;
        let plan = Plan::parse(&self.plan.bytes)?;
        if req != plan.request(req.grant)
            || req.grant.offer.capability != plan.capability
            || ledger.outcome(&req)? != Phase::Stopped
            || !ledger.pending(&req.intent()?)?.is_empty()
        {
            return Err("stop not proven".into());
        }
        self.agent
            .transfer(recipient, id, self.reviewed.as_ref().ok_or("not reviewed")?)
    }
}
/// Bounded worker pool shared by the desktop and native integration exercise.
pub fn pool(n: usize, limit: usize, run: impl Fn(usize) + Sync) -> bool {
    if !(1..=2).contains(&limit) {
        return false;
    }
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..limit {
            s.spawn(|| {
                loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    if i >= n {
                        break;
                    }
                    run(i);
                }
            });
        }
    });
    true
}
