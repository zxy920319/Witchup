use super::*;
use std::sync::Mutex;
static LIVE: Mutex<Vec<String>> = Mutex::new(Vec::new());
pub(super) fn active(request: &str) -> bool {
    LIVE.lock()
        .is_ok_and(|runs| runs.iter().any(|id| id == request))
}
pub(super) struct Active(String);
impl Active {
    pub(super) fn new(request: &str) -> Self {
        LIVE.lock().unwrap().push(request.to_string());
        Self(request.to_string())
    }
}
impl Drop for Active {
    fn drop(&mut self) {
        LIVE.lock().unwrap().retain(|s| s != &self.0);
    }
}
pub(super) fn seal(request: &str, info: &Value) -> Result<Vec<u8>> {
    crate::coordinator::local_data(
        sha2::Sha256::digest(request.as_bytes()).into(),
        &serde_json::to_vec(info)?,
        true,
    )
}
pub(super) fn read(request: &str, blob: &[u8]) -> Result<Value> {
    Ok(serde_json::from_slice(&crate::coordinator::local_data(
        sha2::Sha256::digest(request.as_bytes()).into(),
        blob,
        false,
    )?)?)
}
// A dispatch receipt is not ticket acceptance. Refresh only through the bound
// project's Client, and never query a ticket supplied by the webview.
pub(crate) fn history(dir: &Path, binding: Option<&Binding>) -> Result<Value> {
    let db = crate::store::control(dir)?;
    if !db.table_exists(None, "mobile_runs")? {
        return Ok(json!([]));
    }
    let rows = db.prepare(
        "SELECT request,ticket,execution,phase,turn,result FROM mobile_runs ORDER BY rowid DESC LIMIT 100"
    )?.query_map([],|r|Ok((
        r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,Option<String>>(2)?,
        r.get::<_,String>(3)?,r.get::<_,i64>(4)?,r.get::<_,Option<Vec<u8>>>(5)?
    )))?.collect::<rusqlite::Result<Vec<_>>>()?;
    let mut out = vec![];
    let mut remaining = 5;
    let thread = id()?;
    for (request, ticket, execution, mut phase, turn, blob) in rows {
        let active = active(&request);
        if matches!(phase.as_str(), "reserved" | "running") && !active {
            phase = "unknown".into()
        }
        let mut info = blob
            .as_deref()
            .map(|b| read(&request, b))
            .transpose()
            .unwrap_or(None)
            .unwrap_or_default();
        if blob.is_some() && info.is_null() {
            phase = "unknown".into()
        }
        let recorded_phase = phase.clone();
        if info["unsent"].is_object() {
            phase = "pending".into()
        }
        if let Some(b) = binding
            && !active
            && !info["unsent"].is_object()
            && info.is_object()
            && remaining > 0
            && matches!(
                phase.as_str(),
                "review" | "failed" | "unknown" | "pending" | "stopped" | "retryable"
            )
            && uuid(&ticket)
            && (info["project"].is_null() || info["project"] == b.project)
        {
            remaining -= 1;
            if let Ok(v) = b.query(&thread, "context", json!({"ticket_id":ticket}))
                && v["ticket_id"] == ticket
                && v["context"]["ticket"]["project_id"] == b.project
            {
                info["project"] = json!(b.project);
                info["key"] = v["ticket_key"].clone();
                info["title"] = v["context"]["ticket"]["title"].clone();
                if v["state"] == "done" {
                    info["dispatch_phase"] = json!(phase);
                    phase = "done".into()
                }
                db.execute(
                    "UPDATE mobile_runs SET result=?,phase=? WHERE request=? AND phase=?",
                    rusqlite::params![seal(&request, &info)?, phase, request, recorded_phase],
                )?;
            } else {
                return Err("ticket status unavailable".into());
            }
        }
        // Never send the full model transcript, launch details or credentials to the UI.
        out.push(json!({
            "dispatchPhase":info["dispatch_phase"], "ticket":ticket, "request":request, "execution":execution, "phase":phase,
            "turn":turn, "title":info["title"], "key":info["key"], "project":info["project"],
            "summary":info["summary"], "blocked":info["blocked"], "branch":info["branch"],
            "changes":info["changes"], "checkout":info["checkout"], "started":info["started"],
            "agent":info["agent"]
        }));
    }
    Ok(Value::Array(out))
}
