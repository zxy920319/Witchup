//! The original reporter supplies an acceptance packet. The renderer can only
//! change local consent. An interrupted write is always read back before retry.
use super::*;
use crate::store::control;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

type Id = [u8; 16];

#[derive(Serialize, Debug)]
pub struct Choice {
    pub enabled: bool,
    pub generation: i64,
    pub attempts: i64,
    pub state: String,
}

pub(super) fn db(dir: &Path) -> Result<Connection> {
    let c = control(dir)?;
    c.execute_batch(
        "CREATE TABLE IF NOT EXISTS auto_finish(
      execution BLOB PRIMARY KEY NOT NULL REFERENCES desktop_requests(execution),
      digest BLOB NOT NULL, enabled INTEGER NOT NULL DEFAULT 0,
      generation INTEGER NOT NULL DEFAULT 0, attempts INTEGER NOT NULL DEFAULT 0,
      state TEXT NOT NULL DEFAULT 'off', submission BLOB, last_try INTEGER NOT NULL DEFAULT 0);",
    )?;
    Ok(c)
}
fn local(dir: &Path, id: Id) -> Result<(Ledger, Request)> {
    let l = Ledger::open(dir)?;
    let req: Request = canonical(&l.desktop_frame(id)?)?;
    let k = req.intent()?;
    if k.execution != id || l.existing(&k)?.is_none() {
        return Err("unknown delegation".into());
    }
    Ok((l, req))
}
pub(super) fn choice(c: &Connection, r: &Request) -> Result<Choice> {
    let k = r.intent()?;
    let row = c
        .query_row(
            "SELECT digest,enabled,generation,attempts,state FROM auto_finish WHERE execution=?",
            [k.execution],
            |r| {
                Ok((
                    r.get::<_, [u8; 32]>(0)?,
                    Choice {
                        enabled: r.get(1)?,
                        generation: r.get(2)?,
                        attempts: r.get(3)?,
                        state: r.get(4)?,
                    },
                ))
            },
        )
        .optional()?;
    match row {
        Some((d, v)) if d == k.digest => Ok(v),
        Some(_) => Err("delegation changed".into()),
        None => Ok(Choice {
            enabled: false,
            generation: 0,
            attempts: 0,
            state: "off".into(),
        }),
    }
}
pub fn read(dir: &Path, id: Id) -> Result<Choice> {
    let (_, r) = local(dir, id)?;
    choice(&db(dir)?, &r)
}
pub fn select(
    dir: &Path,
    id: Id,
    generation: i64,
    enabled: bool,
    confirm: impl FnOnce(&str) -> bool,
) -> Result<Choice> {
    let (l, r) = local(dir, id)?;
    let k = r.intent()?;
    let c = db(dir)?;
    let old = choice(&c, &r)?;
    if old.generation != generation || old.state == "done" {
        return Err("stale choice".into());
    }
    if enabled {
        let t = r.grant.offer.target;
        if matches!(
            l.existing(&k)?.as_deref(),
            Some("cancelled" | "unknown" | "complete") | None
        ) {
            return Err("stopped".into());
        }
        if !confirm(&format!(
            "工单 {}\n执行 {}\n允许补报本次回执，并在原会话提交逐项通过的验收证据后自动完工？不会重跑工具、发布或授权删除工作树。",
            uuid(t.ticket),
            uuid(id)
        )) {
            return Ok(old);
        }
    }
    let n = c.execute(
        "INSERT INTO auto_finish(execution,digest,enabled,generation,state)
        VALUES(?1,?2,?3,1,?4) ON CONFLICT(execution) DO UPDATE SET
        enabled=?3,generation=generation+1,attempts=0,last_try=0,
        state=CASE WHEN ?3 AND submission IS NOT NULL THEN 'verify' ELSE ?4 END
        WHERE generation=?5 AND digest=?2 AND state!='done'",
        params![
            id,
            k.digest,
            enabled,
            if enabled { "waiting" } else { "off" },
            generation
        ],
    )?;
    if n != 1 {
        return Err("changed".into());
    }
    choice(&c, &r)
}
pub fn pause(dir: &Path) -> Result<()> {
    db(dir)?.execute(
        "UPDATE auto_finish SET enabled=0,generation=generation+1,state='paused' WHERE enabled=1",
        [],
    )?;
    Ok(())
}
fn active(c: &Connection, r: &Request, g: i64) -> bool {
    choice(c, r).is_ok_and(|v| v.enabled && v.generation == g && v.state != "done")
}
fn state(c: &Connection, id: Id, g: i64, s: &str) -> Result<()> {
    if c.execute("UPDATE auto_finish SET state=?3,enabled=CASE WHEN ?3 IN ('done','stopped','limit') THEN 0 ELSE enabled END
        WHERE execution=?1 AND generation=?2 AND enabled=1",params![id,g,s])?!=1{return Err("cancelled".into())}
    Ok(())
}
fn terminal(l: &Ledger, r: &Request) -> Result<&'static str> {
    let k = r.intent()?;
    let result = match (l.outcome(r)?, r.grant.offer.capability) {
        (Phase::Applied, Capability::CodexFilterChange) => "verified_change",
        (Phase::Proposed, Capability::CodexFilterChange) => {
            return Err("change not verified".into());
        }
        (Phase::Proposed, _) => "exit_ok",
        _ => return Err("not terminal".into()),
    };
    l.checks(&k)?;
    if !l
        .timeline(k.execution)?
        .last()
        .is_some_and(|e| e.0 == result)
    {
        return Err("receipt mismatch".into());
    }
    Ok(result)
}
// No launch fallback. The execution lease prevents racing an active worker.
fn reconcile_only(dir: &Path, l: &Ledger, r: &Request, live: &dyn Fn() -> bool) -> Result<()> {
    let last = terminal(l, r)?;
    let t = r.grant.offer.target;
    let mut desk = Desktop::open(dir, t)?;
    if !live() || desk.recovery_request(l)? != *r {
        return Err("changed".into());
    }
    let client = Client::open(t)?;
    let offer = desk.reconcile_offer(r)?;
    let g: Grant = canonical(&client.exchange("offer", &offer, live)?)?;
    desk.accept(g)?;
    let delivery = (|| -> Result<()> {
        for event in desk.pending(l, r)? {
            if !live() {
                return Err("cancelled".into());
            }
            let ack: Receipt = canonical(&client.exchange("receipt", &event, live)?)?;
            desk.acknowledge(l, r, &ack)?;
        }
        Ok(())
    })();
    let status = client.withdraw(&mut desk, g)?;
    delivery?;
    if !live()
        || status.cancel_requested
        || status.phase != last
        || status.available
        || status.sequence <= 0
        || !l.pending(&r.intent()?)?.is_empty()
    {
        return Err("not confirmed".into());
    }
    if l.checkout_state(t.execution)? == Some("reserved") {
        release_confirmed(l, r, &status)?;
    }
    Ok(())
}
pub fn recover_pending(dir: &Path, live: impl Fn() -> bool) -> Result<()> {
    let c = db(dir)?;
    c.execute("UPDATE auto_finish SET enabled=0,state='limit' WHERE enabled=1 AND attempts>=3 AND state='recovering' AND last_try<=unixepoch()-60",[])?;
    let mut stmt=c.prepare("SELECT a.execution,a.generation FROM auto_finish a JOIN turns t ON t.execution=a.execution
        WHERE a.enabled=1 AND a.submission IS NULL AND a.last_try<=unixepoch()-60
        AND (t.phase IN ('cancelled','unknown') OR (t.phase IN ('applied','proposed') AND (
            EXISTS(SELECT 1 FROM turn_events e WHERE e.execution=a.execution AND e.ack=0)
            OR EXISTS(SELECT 1 FROM checkout_assignments w WHERE w.execution=a.execution AND w.released IS NULL))))
        ORDER BY a.last_try LIMIT 32")?;
    let rows = stmt
        .query_map([], |r| Ok((r.get::<_, Id>(0)?, r.get::<_, i64>(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    drop(stmt);
    for (id, g) in rows {
        if !live() {
            break;
        }
        let (l, r) = local(dir, id)?;
        if matches!(
            l.existing(&r.intent()?)?.as_deref(),
            Some("cancelled" | "unknown")
        ) {
            state(&c, id, g, "stopped")?;
            continue;
        }
        if terminal(&l, &r).is_err() {
            continue;
        }
        if l.pending(&r.intent()?)?.is_empty() && l.checkout_state(id)? != Some("reserved") {
            continue;
        }
        if c.execute("UPDATE auto_finish SET attempts=attempts+1,last_try=unixepoch(),state='recovering'
            WHERE execution=? AND generation=? AND enabled=1 AND submission IS NULL AND attempts<3 AND last_try<=unixepoch()-60",params![id,g])?!=1{continue}
        let valid = || live() && active(&c, &r, g);
        let ok = reconcile_only(dir, &l, &r, &valid).is_ok();
        if valid() {
            state(
                &c,
                id,
                g,
                if ok {
                    "waiting"
                } else if choice(&c, &r)?.attempts >= 3 {
                    "limit"
                } else {
                    "offline"
                },
            )?
        }
    }
    Ok(())
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Merge {
    pr: u64,
    head: String,
    result: String,
    contribution: String,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Packet {
    execution: [u8; 16],
    request_id: String,
    summary: String,
    passed: bool,
    human_required: bool,
    evidence: BTreeMap<String, String>,
    #[serde(default)]
    merges: Vec<Merge>,
}
fn validate(p: &Packet, t: Target, ctx: &Value) -> Result<Value> {
    let task = &ctx["context"]["ticket"];
    if !p.passed
        || p.human_required
        || p.summary.trim().is_empty()
        || ctx["state"] != "in_progress"
        || ctx["execution_id"] != uuid(t.execution)
        || ctx["ticket_id"] != uuid(t.ticket)
        || ctx["snapshot_id"] != uuid(t.snapshot)
        || ctx["row_version"] != t.revision
        || task["id"] != uuid(t.ticket)
        || task["project_id"] != uuid(t.project)
        || ctx["context"]["leaf"] != true
        || ctx["context"]["charter_changed_since_start"] == true
    // The snapshot may retain the original todo board_state.
    {
        return Err("changed or requires review".into());
    }
    let def = &task["definition"];
    let criteria = def["acceptance"].as_array().ok_or("missing criteria")?;
    let mut keys = std::collections::BTreeSet::new();
    for ac in criteria {
        let id = ac["id"].as_str().ok_or("criterion")?;
        if !keys.insert(id) {
            return Err("duplicate criterion".into());
        }
    }
    if keys.is_empty() {
        return Err("missing acceptance".into());
    }
    if !def["goal"].is_null() && def["goal"] != "" || !def["goal_reference"].is_null() {
        keys.extend(["goal.status", "goal.result", "goal.evidence", "goal.gaps"]);
        if p.evidence.get("goal.status").map(String::as_str) != Some("achieved") {
            return Err("unmet goal".into());
        }
    }
    if keys.len() != p.evidence.len()
        || keys
            .iter()
            .any(|id| p.evidence.get(*id).is_none_or(|v| v.trim().is_empty()))
    {
        return Err("incomplete evidence".into());
    }
    match task["type"].as_str() {
        Some("code")
            if (1..=10).contains(&p.merges.len())
                && p.merges.iter().all(|m| {
                    m.pr > 0
                        && !m.contribution.trim().is_empty()
                        && [&m.head, &m.result]
                            .iter()
                            .all(|v| v.len() == 40 && v.bytes().all(|b| b.is_ascii_hexdigit()))
                }) =>
        {
            ()
        }
        Some("general") if p.merges.is_empty() => (),
        _ => return Err("missing merge or unsupported task".into()),
    }
    Ok(
        json!({"ticket_id":uuid(t.ticket),"snapshot_id":uuid(t.snapshot),"row_version":t.revision,
        "execution_id":uuid(t.execution),"request_id":p.request_id,"summary":p.summary,"evidence":p.evidence,"merges":p.merges}),
    )
}

// Native reporter only. The WebView never sees acceptance text, a thread ID,
// or an operation that can submit evidence on behalf of another session.
fn exchange(t: Target, op: &str, input: &Value, live: &dyn Fn() -> bool) -> Result<Value> {
    let project = uuid(t.project);
    if crate::compat_option_env!("WUMODE_EVIDENCE_PROJECT", "WITCHUP_EVIDENCE_PROJECT") != Some(project.as_str()) {
        return Err("unbound project".into());
    }
    let device = crate::compat_option_env!("WUMODE_EVIDENCE_DEVICE", "WITCHUP_EVIDENCE_DEVICE").ok_or("device")?;
    let pin = crate::compat_option_env!("WUMODE_EVIDENCE_CLIENT_SHA256", "WITCHUP_EVIDENCE_CLIENT_SHA256").ok_or("client pin")?;
    let home = profile()?;
    let image = crate::names::cli_image(&home);
    let mut pins = Pins::default();
    let _image = pins.file(&image, pin)?;
    let cwd = tempfile::tempdir()?;
    pins.dir(cwd.path())?;
    let mut env = environment(&home)?;
    env.insert("CODEX_THREAD_ID".into(), std::env::var("CODEX_THREAD_ID")?);
    if !live() {
        return Err("cancelled".into());
    }
    let out = Run {
        single_process: true,
        image: &image,
        env,
        args: &["--device", device, "--project", &project, op],
        input: &serde_json::to_vec(input)?,
        cwd: cwd.path(),
        timeout: Duration::from_secs(30),
    }
    .execute(|_| Ok(()), live)?;
    if out.code != 0 || out.diagnostics != 0 || out.stdout.len() > 524288 {
        return Err("hub unavailable".into());
    }
    crate::unique::check(&out.stdout).map_err(|_| "ambiguous reply")?;
    let v: Value = serde_json::from_slice(&out.stdout)?;
    if v["device_id"] != device || !v["session_id"].as_str().is_some_and(evidence::uuid_text) {
        return Err("wrong session".into());
    }
    Ok(v)
}

fn deliver(
    c: &Connection,
    r: &Request,
    g: i64,
    p: &Packet,
    mut call: impl FnMut(&str, &Value) -> Result<Value>,
    verify: impl FnOnce() -> Result<()>,
) -> Result<()> {
    let t = r.grant.offer.target;
    let id = t.execution;
    if p.execution != id {
        return Err("wrong execution".into());
    }
    let live = || active(c, r, g);
    let status = call("status", &json!({}))?;
    let session = &status["session_id"];
    let grants = &status["context"];
    if !session.is_string()
        || grants["project_id"] != uuid(t.project)
        || grants["access_pending"] != false
        || grants["project_scopes"]["execution:complete"] != true
        || grants["project_scopes"]["read"] != true
        || !live()
    {
        return Err("authorization".into());
    }
    let selector = json!({"ticket_id":uuid(t.ticket)});
    let ctx = call("context", &selector)?;
    if ctx["session_id"] != *session
        || ctx["ticket_id"] != uuid(t.ticket)
        || ctx["snapshot_id"] != uuid(t.snapshot)
        || !live()
    {
        return Err("session changed".into());
    }
    let digest: [u8; 32] = Sha256::digest(serde_json::to_vec(p)?).into();
    let prior: Option<[u8; 32]> = c.query_row(
        "SELECT submission FROM auto_finish WHERE execution=?",
        [id],
        |row| row.get(0),
    )?;
    if prior.is_some_and(|d| d != digest) {
        return Err("different submission".into());
    }
    if ctx["state"] == "done" {
        // A pre-existing manual completion is not an ACK for this operation.
        let result = call("evidence", &selector)?;
        let trace = &result["evidence"];
        let same = prior.is_some()
            && result["session_id"] == *session
            && trace["Ticket"] == uuid(t.ticket)
            && trace["Deliveries"].as_array().is_some_and(|rows| {
                rows.iter()
                    .any(|row| row["Current"] == true && row["Execution"] == uuid(id))
            });
        return state(c, id, g, if same { "done" } else { "stopped" });
    }
    let body = validate(p, t, &ctx)?;
    if !live() {
        return Err("cancelled".into());
    }
    verify()?;
    if !live() {
        return Err("cancelled".into());
    }
    let current = call("context", &selector)?;
    if current["session_id"] != *session || validate(p, t, &current)? != body {
        return Err("context drift".into());
    }
    // Durable fence and stable idempotency key before the only remote write.
    if c.execute(
        "UPDATE auto_finish SET submission=?1,state='verify' WHERE execution=?2 AND generation=?3
        AND enabled=1 AND (submission IS NULL OR submission=?1)",
        params![digest, id, g],
    )? != 1
        || !live()
    {
        return Err("cancelled".into());
    }
    let reply = call("complete", &body)?;
    if reply["session_id"] != *session
        || reply["ticket_id"] != uuid(t.ticket)
        || reply["state"] != "done"
    {
        return Err("unconfirmed".into());
    }
    let done = call("context", &selector)?;
    if done["session_id"] != *session
        || done["ticket_id"] != uuid(t.ticket)
        || done["state"] != "done"
    {
        return Err("unconfirmed".into());
    }
    state(c, id, g, "done")
}

pub fn submit(dir: &Path, bytes: &[u8]) -> Result<Choice> {
    if bytes.len() > 65536 {
        return Err("oversized".into());
    }
    crate::unique::check(bytes).map_err(|_| "ambiguous")?;
    let p: Packet = serde_json::from_slice(bytes)?;
    if !evidence::uuid_text(&p.request_id) {
        return Err("request id".into());
    }
    let id = p.execution;
    let (l, r) = local(dir, id)?;
    let c = db(dir)?;
    let v = choice(&c, &r)?;
    if !v.enabled {
        if v.state == "done" {
            let hash: [u8; 32] = Sha256::digest(serde_json::to_vec(&p)?).into();
            let saved: [u8; 32] = c.query_row(
                "SELECT submission FROM auto_finish WHERE execution=?",
                [id],
                |row| row.get(0),
            )?;
            if saved != hash {
                return Err("different packet".into());
            }
        }
        return Ok(v);
    }
    let g = v.generation;
    let _lock = std::fs::File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .share_mode(0)
        .custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT)
        .open(dir.join("finish.lock"))?;
    let live = || active(&c, &r, g);
    terminal(&l, &r)?;
    if !live() {
        return Err("cancelled".into());
    }
    let result = deliver(
        &c,
        &r,
        g,
        &p,
        |op, data| exchange(r.grant.offer.target, op, data, &live),
        || reconcile_only(dir, &l, &r, &live),
    );
    if result.is_err() && live() {
        c.execute("UPDATE auto_finish SET attempts=attempts+1,
            state=CASE WHEN attempts>=2 THEN 'limit' WHEN submission IS NOT NULL THEN 'verify' ELSE 'review' END,
            enabled=CASE WHEN attempts>=2 THEN 0 ELSE enabled END
            WHERE execution=? AND generation=? AND enabled=1",params![id,g])?;
    }
    choice(&c, &r)
}
use std::os::windows::fs::OpenOptionsExt;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::delegation::Offer;

    pub(super) fn fixture(dir: &Path) -> Result<(Request, Packet, Value)> {
        let t = Target {
            workspace: [1; 16],
            project: [2; 16],
            device: [3; 16],
            operator: [4; 16],
            ticket: [5; 16],
            execution: [6; 16],
            snapshot: [7; 16],
            revision: 8,
        };
        let req = Request {
            grant: Grant {
                offer: Offer {
                    version: 1,
                    target: t,
                    challenge: [8; 16],
                    capability: Capability::DshProposal,
                },
                lease: [9; 16],
                epoch: 1,
                issued: 1,
                expires: i64::MAX,
            },
            request: [10; 16],
            approval: [11; 16],
            worktree: [12; 32],
            baseline: [13; 32],
            input: [14; 32],
        };
        let mut ledger = Ledger::open(dir)?;
        ledger.admit_bound(
            &req.intent()?,
            true,
            || true,
            Some(&serde_json::to_vec(&req)?),
        )?;
        let p = Packet {
            execution: t.execution,
            request_id: uuid([22; 16]),
            summary: "verified".into(),
            passed: true,
            human_required: false,
            evidence: BTreeMap::from([("AC-1".into(), "tested".into())]),
            merges: vec![],
        };
        let ctx = json!({"session_id":"a","ticket_id":uuid(t.ticket),"snapshot_id":uuid(t.snapshot),"row_version":8,
      "state":"in_progress","execution_id":uuid(t.execution),"context":{"leaf":true,"ticket":{
         "id":uuid(t.ticket),"board_state":"todo","project_id":uuid(t.project),"type":"general",
         "definition":{"acceptance":[{"id":"AC-1"}]}}}});
        Ok((req, p, ctx))
    }
    pub(super) fn status(t: Target) -> Value {
        json!({"session_id":"a","context":{"project_id":uuid(t.project),"access_pending":false,
       "project_scopes":{"read":true,"execution:complete":true}}})
    }
    #[test]
    fn consent_and_pause_survive_reopen() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let d = tmp.path();
        let (r, p, _) = fixture(d)?;
        let id = p.execution;
        assert!(!read(d, id)?.enabled);
        assert!(!select(d, id, 0, true, |_| false)?.enabled);
        assert!(select(d, id, 0, true, |_| true)?.enabled);
        assert!(read(d, id)?.enabled);
        assert!(select(d, id, 0, true, |_| true).is_err());
        assert!(read(d, [88; 16]).is_err());
        assert!(submit(d, &serde_json::to_vec(&p)?).is_err());
        assert_eq!(Ledger::open(d)?.existing(&r.intent()?)?.unwrap(), "intent");
        pause(d)?;
        assert!(!read(d, id)?.enabled);
        assert_eq!(submit(d, &serde_json::to_vec(&p)?)?.state, "paused");
        Ok(())
    }
    #[test]
    fn reject_incomplete_or_changed_acceptance() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let (r, mut p, mut ctx) = fixture(tmp.path())?;
        let t = r.grant.offer.target;
        validate(&p, t, &ctx)?;
        p.human_required = true;
        assert!(validate(&p, t, &ctx).is_err());
        p.human_required = false;
        p.passed = false;
        assert!(validate(&p, t, &ctx).is_err());
        p.passed = true;
        ctx["row_version"] = json!(9);
        assert!(validate(&p, t, &ctx).is_err());
        ctx["row_version"] = json!(8);
        ctx["context"]["ticket"]["type"] = json!("code");
        assert!(validate(&p, t, &ctx).is_err());
        p.merges.push(Merge {
            pr: 1,
            head: "a".repeat(40),
            result: "b".repeat(40),
            contribution: "feature".into(),
        });
        validate(&p, t, &ctx)?;
        p.evidence.clear();
        assert!(validate(&p, t, &ctx).is_err());
        Ok(())
    }
    #[test]
    fn lost_ack_and_duplicate_never_repeat_action() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let dir = tmp.path();
        let (r, p, mut ctx) = fixture(dir)?;
        let t = r.grant.offer.target;
        let c = db(dir)?;
        let g = select(dir, p.execution, 0, true, |_| true)?.generation;
        let writes = Cell::new(0);
        let mut call = |op: &str, _: &Value| -> Result<Value> {
            match op {
                "status" => Ok(status(t)),
                "context" => Ok(ctx.clone()),
                "complete" => {
                    writes.set(writes.get() + 1);
                    ctx["state"] = json!("done");
                    Err("ack lost".into())
                }
                "evidence" => Ok(json!({"session_id":"a","evidence":{"Ticket":uuid(t.ticket),
                "Deliveries":[{"Current":true,"Execution":uuid(t.execution)}]}})),
                _ => panic!(),
            }
        };
        assert!(deliver(&c, &r, g, &p, &mut call, || Ok(())).is_err());
        assert_eq!(read(dir, p.execution)?.state, "verify");
        deliver(&c, &r, g, &p, &mut call, || panic!())?;
        assert_eq!(read(dir, p.execution)?.state, "done");
        assert!(!read(dir, p.execution)?.enabled);
        assert_eq!(writes.get(), 1);
        Ok(())
    }
    #[test]
    fn cancellation_before_send_wins() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let dir = tmp.path();
        let (r, p, ctx) = fixture(dir)?;
        let g = select(dir, p.execution, 0, true, |_| true)?.generation;
        let result = deliver(
            &db(dir)?,
            &r,
            g,
            &p,
            |op, _| match op {
                "status" => Ok(status(r.grant.offer.target)),
                "context" => Ok(ctx.clone()),
                _ => panic!(),
            },
            || {
                select(dir, p.execution, g, false, |_| panic!())?;
                Ok(())
            },
        );
        assert!(result.is_err());
        assert!(!read(dir, p.execution)?.enabled);
        Ok(())
    }
}
#[cfg(test)]
pub(crate) fn simulated_completion(
    dir: &Path,
    id: Id,
    automatic: bool,
    confirm: impl Fn() -> bool,
) -> Result<bool> {
    let (_, r) = local(dir, id)?;
    let t = r.grant.offer.target;
    let c = db(dir)?;
    let g = if automatic {
        select(dir, id, 0, true, |_| true)?.generation
    } else {
        0
    };
    let packet = Packet {
        execution: id,
        request_id: uuid([22; 16]),
        summary: "checked".into(),
        passed: true,
        human_required: false,
        evidence: BTreeMap::from([("AC-1".into(), "tested".into())]),
        merges: vec![Merge {
            pr: 1,
            head: "a".repeat(40),
            result: "b".repeat(40),
            contribution: "feature".into(),
        }],
    };
    let done = Cell::new(false);
    let mut hub = |op: &str, _: &Value| -> Result<Value> {
        match op {
            "status" => Ok(
                json!({"session_id":"fixture","context":{"project_id":uuid(t.project),
              "access_pending":false,"project_scopes":{"read":true,"execution:complete":true}}}),
            ),
            "context" => Ok(
                json!({"session_id":"fixture","ticket_id":uuid(t.ticket),"snapshot_id":uuid(t.snapshot),
              "row_version":t.revision,"state":if done.get(){"done"}else{"in_progress"},"execution_id":uuid(id),
              "context":{"leaf":true,"ticket":{"id":uuid(t.ticket),"board_state":"todo",
              "project_id":uuid(t.project),"type":"code","definition":{"acceptance":[{"id":"AC-1"}]}}}}),
            ),
            "complete" => {
                assert!(!done.replace(true));
                Ok(json!({"session_id":"fixture","ticket_id":uuid(t.ticket),"state":"done"}))
            }
            _ => panic!(),
        }
    };
    if active(&c, &r, g) {
        deliver(&c, &r, g, &packet, &mut hub, || Ok(()))?;
        assert_eq!(choice(&c, &r)?.state, "done");
    } else {
        assert!(!done.get());
        done.set(confirm());
    }
    Ok(done.get())
}

#[cfg(test)]
#[test]
fn single_ticket_simulated_completion() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (_, packet, _) = tests::fixture(dir.path())?;
    assert!(!simulated_completion(
        dir.path(),
        packet.execution,
        false,
        || false
    )?);
    assert!(simulated_completion(
        dir.path(),
        packet.execution,
        true,
        || panic!()
    )?);
    Ok(())
}

#[test]
#[ignore = "explicit read-only issuer status and active ticket context"]
fn inspect_live_task() -> Result<()> {
    let parse = |new: &str, old: &str| -> Result<[u8; 16]> {
        let text = crate::names::env_var(new, old)?;
        Ok(u128::from_str_radix(&text.replace('-', ""), 16)?.to_be_bytes())
    };
    let t = Target {
        workspace: [1; 16],
        project: parse("WUMODE_EVIDENCE_PROJECT", "WITCHUP_EVIDENCE_PROJECT")?,
        device: parse("WUMODE_EVIDENCE_DEVICE", "WITCHUP_EVIDENCE_DEVICE")?,
        operator: [2; 16],
        ticket: parse("WUMODE_TEST_TASK", "WITCHUP_TEST_TASK")?,
        execution: parse("WUMODE_TEST_RUN", "WITCHUP_TEST_RUN")?,
        snapshot: parse("WUMODE_TEST_SNAPSHOT", "WITCHUP_TEST_SNAPSHOT")?,
        revision: crate::names::env_var("WUMODE_TEST_ROW", "WITCHUP_TEST_ROW")?.parse()?,
    };
    let status = exchange(t, "status", &json!({}), &|| true)?;
    assert_eq!(status["context"]["project_id"], uuid(t.project));
    assert_eq!(
        status["context"]["project_scopes"]["execution:complete"],
        true
    );
    let ctx = exchange(t, "context", &json!({"ticket_id":uuid(t.ticket)}), &|| true)?;
    assert_eq!(ctx["session_id"], status["session_id"]);
    assert_eq!(ctx["state"], "in_progress");
    assert_eq!(ctx["execution_id"], uuid(t.execution));
    assert_eq!(ctx["snapshot_id"], uuid(t.snapshot));
    assert_eq!(ctx["row_version"], t.revision);
    Ok(())
}

#[test]
#[ignore = "explicit local Desktop debug build and PowerShell 7 only"]
fn headless_packet_roundtrip() -> Result<()> {
    use std::{
        io::Write,
        process::{Command, Stdio},
    };
    let host = std::env::current_exe()?
        .ancestors()
        .find(|p| p.ends_with("debug"))
        .ok_or("debug build")?
        .join("WuMode.exe");
    let script = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .ok_or("desktop")?
        .join("client/task.ps1");
    let hash = format!("{:x}", Sha256::digest(std::fs::read(&host)?));
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path().join("app.wumode.desktop.preview");
    std::fs::create_dir(&dir)?;
    std::fs::write(dir.join("update.lock"), [])?;
    let (r, p, mut ctx) = tests::fixture(&dir)?;
    let t = r.grant.offer.target;
    let run = |expected: &str, code: i32| -> Result<()> {
        let mut child = Command::new("pwsh")
            .arg("-NoProfile")
            .arg("-File")
            .arg(&script)
            .args(["evidence", "-OperationId", &uuid(p.execution), "-Desktop"])
            .arg(&host)
            .args(["-DesktopSha256", &hash])
            .env("LOCALAPPDATA", tmp.path())
            .env_remove("CODEX_THREAD_ID")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        child
            .stdin
            .take()
            .unwrap()
            .write_all(&serde_json::to_vec(&p)?)?;
        let output = child.wait_with_output()?;
        assert_eq!(output.status.code(), Some(code));
        let v: Value = serde_json::from_slice(&output.stdout)?;
        assert_eq!(v["completion"], expected);
        Ok(())
    };
    run("off", 47)?;
    select(&dir, p.execution, 0, true, |_| true)?;
    pause(&dir)?;
    run("paused", 47)?;
    let g = select(&dir, p.execution, 2, true, |_| true)?.generation;
    deliver(
        &db(&dir)?,
        &r,
        g,
        &p,
        |op, _| match op {
            "status" => Ok(tests::status(t)),
            "context" => Ok(ctx.clone()),
            "complete" => {
                ctx["state"] = json!("done");
                Ok(ctx.clone())
            }
            _ => panic!(),
        },
        || Ok(()),
    )?;
    run("done", 0)?;
    run("done", 0)?;
    Ok(())
}
