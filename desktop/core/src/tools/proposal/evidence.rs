//! Read-only, opt-in Hub trace. A ticket key selects a record in the pinned
//! project. It never grants access to a device, repository or execution.
use super::*;
use crate::review::RemoteEvidence;
use serde_json::{Value, json};

pub(super) fn uuid_text(s: &str) -> bool {
    s.len() == 36
        && s.bytes().enumerate().all(|(i, b)| {
            if [8, 13, 18, 23].contains(&i) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
        && s.bytes().any(|b| b != b'0' && b != b'-')
}
pub fn evidence_project(key: &str) -> Result<&'static str> {
    if !cfg!(debug_assertions)
        || key.is_empty()
        || key.len() > 60
        || !uuid_text(key)
            && !key
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'-')
    {
        return Err("invalid ticket".into());
    }
    crate::compat_option_env!("WUMODE_EVIDENCE_PROJECT", "WITCHUP_EVIDENCE_PROJECT")
        .filter(|p| uuid_text(p))
        .ok_or_else(|| "missing project".into())
}
pub(crate) fn trace(key: &str, live: impl Fn() -> bool) -> Result<(Value, Value)> {
    read_trace(key, None, &live)
}
pub(crate) fn require_done(
    key: &str,
    binding: (&str, &str, &str, &str),
    branch: &str,
    target: &str,
    live: &dyn Fn() -> bool,
) -> Result<()> {
    read_trace(key, Some((binding, branch, target)), live).map(|_| ())
}
fn read_trace(
    key: &str,
    done: Option<((&str, &str, &str, &str), &str, &str)>,
    live: &dyn Fn() -> bool,
) -> Result<(Value, Value)> {
    let project = evidence_project(key)?;
    let device = crate::compat_option_env!("WUMODE_EVIDENCE_DEVICE", "WITCHUP_EVIDENCE_DEVICE")
        .filter(|d| uuid_text(d))
        .ok_or("missing device")?;
    let pin = crate::compat_option_env!("WUMODE_EVIDENCE_CLIENT_SHA256", "WITCHUP_EVIDENCE_CLIENT_SHA256").ok_or("missing client")?;
    let home = profile()?;
    let image = crate::names::cli_image(&home);
    let mut pins = Pins::default();
    let _image = pins.file(&image, pin)?;
    let cwd = tempfile::tempdir()?;
    pins.dir(cwd.path())?;
    let read = |op: &str, input: Value| -> Result<Value> {
        if !live() {
            return Err("cancelled".into());
        }
        let mut env = environment(&home)?;
        env.insert(
            "CODEX_THREAD_ID".into(),
            std::env::var("CODEX_THREAD_ID").map_err(|_| "native session missing")?,
        );
        let out = Run {
            single_process: true,
            image: &image,
            env,
            args: &["--device", device, "--project", project, op],
            input: &serde_json::to_vec(&input)?,
            cwd: cwd.path(),
            timeout: Duration::from_secs(18),
        }
        .execute(|_| Ok(()), &live)?;
        if !live() || out.code != 0 || out.diagnostics != 0 || out.stdout.len() > 524288 {
            return Err("hub unavailable".into());
        }
        crate::unique::check(&out.stdout).map_err(|_| "ambiguous trace")?;
        let data: Value = serde_json::from_slice(&out.stdout)?;
        if data["device_id"] != device {
            return Err("device changed".into());
        }
        Ok(data)
    };
    let status = read("status", json!({}))?;
    if status["context"]["project_id"] != project || status["context"]["access_pending"] != false {
        return Err("binding changed".into());
    }
    let overview = read("overview", json!({}))?;
    let ctx = &overview["context"];
    if ctx["ID"] != project || status["session_id"] != overview["session_id"] {
        return Err("wrong project".into());
    }
    let mut ids = ctx["TicketKeys"]
        .as_object()
        .ok_or("missing keys")?
        .iter()
        .filter(|(id, name)| {
            if uuid_text(key) {
                id.as_str() == key
            } else {
                *name == key
            }
        });
    let (ticket, name) = ids.next().ok_or("unknown ticket")?;
    if !uuid_text(ticket) || ids.next().is_some() {
        return Err("ambiguous ticket".into());
    }
    let key = name.as_str().ok_or("missing key")?;
    evidence_project(key)?;
    let result = read("evidence", json!({"ticket_id":ticket}))?;
    if result["session_id"] != overview["session_id"]
        || !result["session_id"].as_str().is_some_and(uuid_text)
        || result["ticket_id"] != *ticket
        || result["ticket_key"] != key
        || result["evidence"]["Ticket"] != *ticket
        || result["evidence"]["TicketKey"] != key
    {
        return Err("changed ticket".into());
    }
    if let Some((binding, branch, target)) = done {
        let (id, execution, snapshot, digest) = binding;
        let mut current = result["evidence"]["Deliveries"]
            .as_array()
            .ok_or("missing deliveries")?
            .iter()
            .filter(|v| v["Current"] == true);
        let row = current.next().ok_or("no current delivery")?;
        if current.next().is_some()
            || row["Execution"] != execution
            || row["Git"]["Snapshot"] != snapshot
            || row["Digest"] != digest
        {
            return Err("delivery changed".into());
        }
        let now = read("context", json!({"ticket_id":ticket}))?;
        let task = &now["context"]["ticket"];
        if ticket != id
            || now["session_id"] != overview["session_id"]
            || now["ticket_id"] != id
            || now["state"] != "done"
            || task["id"] != id
            || task["project_id"] != project
            // board_state belongs to the frozen task definition.
            || now["snapshot_id"] != snapshot
            || task["work_branch"] != branch
            || task["target_branch"] != target
            || status["context"]["project_scopes"]["read"] != true
            || !live()
        {
            return Err("completion changed".into());
        }
    }
    Ok((ctx["Repository"].clone(), result["evidence"].clone()))
}

pub(crate) fn matches(repo: &Value, trace: &Value, number: u64, remote: &RemoteEvidence) -> bool {
    if remote.checks.is_none()
        || remote.state != "merged"
        || remote.included != Some(true)
        || remote.merge.is_none()
        || remote.repo_id == 0
        || remote.repo_id != remote.source_id
        || repo["id"] != remote.repo_id
        || repo["revision"].as_u64().unwrap_or_default() == 0
    {
        return false;
    }
    let Some(rows) = trace["Deliveries"].as_array() else {
        return false;
    };
    let mut current = rows.iter().filter(|v| v["Current"] == true);
    let Some(d) = current.next() else {
        return false;
    };
    let git = &d["Git"];
    if current.next().is_some()
        || ![
            &d["Completion"],
            &d["Binding"],
            &d["Execution"],
            &git["Snapshot"],
        ]
        .iter()
        .all(|v| v.as_str().is_some_and(uuid_text))
        || git["Repository"] != repo["id"]
        || git["BindingRevision"] != repo["revision"]
        || git["Target"] != remote.target
        || git["Branch"] != remote.source
        || !d["Digest"]
            .as_str()
            .is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return false;
    }
    let Some(steps) = trace["Steps"].as_array() else {
        return false;
    };
    if steps
        .iter()
        .filter(|s| {
            s["Execution"] == d["Execution"]
                && s["Snapshot"] == git["Snapshot"]
                && s["Digest"] == d["Digest"]
        })
        .count()
        != 1
    {
        return false;
    }
    let Some(merges) = git["Merges"].as_array() else {
        return false;
    };
    let Some(last) = merges.last() else {
        return false;
    };
    let mut pulls = merges.iter().filter(|m| m["pr"] == number);
    let Some(m) = pulls.next() else { return false };
    pulls.next().is_none()
        && git["Result"].as_str().is_some_and(|sha| {
            sha.len() == 40
                && sha.bytes().all(|b| b.is_ascii_hexdigit())
                && sha.bytes().any(|b| b != b'0')
        })
        && git["Result"] == last["result"]
        && m["head"] == remote.head
        && m["result"].as_str() == remote.merge.as_deref()
}
