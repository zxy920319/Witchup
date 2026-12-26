use super::*;
use wumode_core::service::{Reply, serve};
#[derive(Default, Serialize, Clone)]
pub(super) struct Ticket {
    pub(super) id: u64,
    state: &'static str,
    scan: Option<i64>,
}
impl Ticket {
    pub fn begin(&mut self) {
        self.id += 1;
        self.state = "running";
        self.scan = None
    }
    pub fn cancelled(&mut self) {
        self.state = "cancelled";
    }
    pub fn finish(&mut self, res: &wumode_core::Result<Summary>, active: bool, partial: bool) {
        self.state = match res {
            Ok(s) => {
                self.scan = Some(s.id);
                if !partial { "complete" } else { "partial" }
            }
            Err(_) if !active => "cancelled",
            Err(_) => "failed",
        }
    }
}
fn call(j: &mut Job, frame: &[u8]) -> Reply {
    let busy = j.grant.is_some() || j.quitting;
    let reply = j.service.call(frame, busy);
    if reply.code == "ok"
        && serde_json::from_slice::<serde_json::Value>(frame)
            .is_ok_and(|q| matches!(q["action"].as_str(), Some("stop" | "restart")))
    {
        meter::revoke(j);
        j.workspace_access.invalidate();
    }
    reply
}
pub(super) fn listen(d: Arc<Desktop>) {
    std::thread::spawn(move || {
        let _ = serve(std::io::stdin().lock(), std::io::stdout().lock(), |frame| {
            local_frame(&d, frame)
        });
        meter::revoke(&mut d.job.lock().unwrap());
    });
}
pub(super) fn local_frame(d: &Desktop, frame: &[u8]) -> Reply {
    let probe = {
        let mut j = d.job.lock().unwrap();
        j.service.access_query(frame).and_then(|target| {
            if j.paused || j.quitting {
                None
            } else {
                j.workspace_access.begin(target)
            }
        })
    };
    if let Some(probe) = probe {
        let result = probe.run();
        let mut j = d.job.lock().unwrap();
        let mut reply = call(&mut j, br#"{"action":"capabilities"}"#);
        if j.service.access_query(frame).is_none() || j.paused || j.quitting {
            reply.code = "stale_endpoint";
        } else if let Some(report) = j.workspace_access.finish(result) {
            reply.workspace = serde_json::to_value(report).ok();
        } else {
            reply.code = "stale_target";
        }
        return reply;
    }
    let meter = d.job.lock().unwrap().service.meter_query(frame);
    if let Some(q) = meter {
        let result = crate::meter::local(d, &q);
        let mut j = d.job.lock().unwrap();
        let mut reply = call(&mut j, br#"{"action":"capabilities"}"#);
        if j.service.meter_query(frame).is_none() || j.paused || j.quitting {
            reply.code = "stale_endpoint";
        } else if let Ok(value) = result {
            reply.workspace = Some(value)
        } else {
            reply.code = "denied"
        }
        return reply;
    }
    let update = d.job.lock().unwrap().service.decision_update(frame);
    if let Some((action, token)) = update {
        let result = overview::update_decision(d, &token, &action);
        let mut reply = call(&mut d.job.lock().unwrap(), frame);
        if reply.code == "ok" {
            match result {
                Ok(state) => reply.workspace = Some(state),
                Err(_) => reply.code = "unavailable",
            }
        }
        return reply;
    }
    let source = d.job.lock().unwrap().service.workspace_query(frame);
    if let Some(source) = source {
        let result = overview::read(d, source);
        let mut reply = call(&mut d.job.lock().unwrap(), frame);
        if reply.code == "ok" {
            match result {
                Ok(data) => reply.workspace = Some(data),
                Err(_) => reply.code = "unavailable",
            }
        }
        return reply;
    }
    let query = d.job.lock().unwrap().service.instance_query(frame);
    let Some(refresh) = query else {
        return call(&mut d.job.lock().unwrap(), frame);
    };
    let result = diagnostics::instances(d, refresh);
    let mut j = d.job.lock().unwrap();
    let mut reply = call(&mut j, frame);
    if reply.code == "ok" {
        match result {
            Ok(value) if !value.is_null() => reply.instances = Some(value),
            Ok(_) => reply.code = "denied",
            Err(_) => reply.code = "unavailable",
        }
    }
    reply
}

#[test]
#[ignore = "queries the current GitHub CLI account only on explicit request"]
fn workspace_protocol_current_pull_decisions() -> wumode_core::Result<()> {
    let tmp = tempfile::tempdir()?;
    let d = Desktop::local(tmp.path().to_owned());
    let epoch = local_frame(&d, br#"{"action":"start"}"#).epoch;
    let input = serde_json::json!({"action":"workspace_pulls","epoch":epoch}).to_string();
    let mut out = Vec::new();
    serve(input.as_bytes(), &mut out, |frame| local_frame(&d, frame))?;
    let v:serde_json::Value=serde_json::from_slice(&out)?;
    assert_eq!(v["code"],"ok");
    let w=&v["workspace"];
    let pr=w["items"].as_array().ok_or("missing items")?;
    let decisions=w["decisions"].as_array().ok_or("missing decisions")?;
    eprintln!("PRs={} decisions={} partial={}",pr.len(),decisions.len(),w["partial"]);
    assert_eq!(w["partial"],false);
    for row in decisions {
        assert!(pr.iter().any(|r|r["url"]==row["targets"][0]["url"] &&
            (r["mine"]==true || r["requested"]==true)));
    }
    Ok(())
}
#[test]
fn workspace_protocol_rechecks_authorization_and_restarts() -> wumode_core::Result<()> {
    let tmp = tempfile::tempdir()?;
    let d = Desktop::local(tmp.path().to_owned());
    let request = |action: &str, epoch: u64| {
        let input = serde_json::json!({"action":action,"epoch":epoch}).to_string();
        let mut out = Vec::new();
        serve(input.as_bytes(), &mut out, |frame| local_frame(&d, frame)).unwrap();
        serde_json::from_slice::<serde_json::Value>(&out).unwrap()
    };
    let epoch = local_frame(&d, br#"{"action":"start"}"#).epoch;
    let v = request("workspace_trees", epoch);
    assert_eq!(v["code"], "ok");
    assert_eq!(v["workspace"]["items"], serde_json::json!([]));
    assert_eq!(v["workspace"]["decisions"], serde_json::json!([]));
    let update = |epoch, action: &str| {
        let frame =
            serde_json::json!({"action":action,"epoch":epoch,"token":"a".repeat(64)}).to_string();
        local_frame(&d, frame.as_bytes())
    };
    assert_eq!(
        update(epoch, "decision_seen").workspace.unwrap()["seen"],
        true
    );
    assert!(
        update(epoch, "decision_later").workspace.unwrap()["later"]
            .as_u64()
            .unwrap()
            > 0
    );
    assert!(request("workspace_sessions", epoch)["workspace"].is_null());
    d.job.lock().unwrap().paused = true;
    assert!(update(epoch, "decision_restore").workspace.is_none());
    assert!(request("workspace_trees", epoch)["workspace"].is_null());
    d.job.lock().unwrap().paused = false;
    let fresh = request("restart", epoch)["epoch"].as_u64().unwrap();
    assert!(update(epoch, "decision_restore").workspace.is_none());
    let flags = update(fresh, "decision_restore").workspace.unwrap();
    assert_eq!(flags["later"], 0);
    assert_eq!(flags["seen"], true);
    assert_eq!(request("workspace_hub", epoch)["code"], "stale_endpoint");
    assert_eq!(request("workspace_trees", fresh)["code"], "ok");
    Ok(())
}
#[derive(Serialize)]
pub struct Status {
    reply: Reply,
    job: Option<Ticket>,
    last: Option<wumode_core::service::Snapshot>,
}
#[tauri::command]
pub async fn local_status(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<Desktop>>,
    request: String,
    cancel: Option<u64>,
) -> Result<Status, String> {
    if window.label() != "main"
        || !window.is_visible().unwrap_or(false)
        || !crate::product_enabled()
    {
        return Err("窗口不可用".into());
    }
    let d = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || inspect(&d, &request, cancel))
        .await
        .map_err(|_| "读取中断")?
}
fn inspect(d: &Desktop, request: &str, cancel: Option<u64>) -> Result<Status, String> {
    // A one-shot UI read never starts, stops or borrows a protocol session.
    if request == "snapshot" && cancel.is_none() {
        let last = wumode_core::service::last(&d.dir).map_err(|_| "无法读取上次完整结果")?;
        let mut j = d.job.lock().unwrap();
        return Ok(Status {
            reply: call(&mut j, br#"{"action":"status"}"#),
            job: (j.scan_job.id > 0).then(|| j.scan_job.clone()),
            last,
        });
    }
    let (reply, job) = {
        let mut j = d.job.lock().unwrap();
        if cancel.is_some() && !j.service.bound_status(request.as_bytes()) {
            return Err("旧连接已失效".into());
        }
        let reply = call(&mut j, request.as_bytes());
        if reply.code != "ok" || reply.state == "offline" {
            return Ok(Status {
                reply,
                job: None,
                last: None,
            });
        }
        if let Some(id) = cancel {
            if id == 0 || j.scan_job.id != id {
                return Err("扫描编号已变化".into());
            }
            if let Some(g) = &j.grant {
                g.revoke();
                j.scan_job.state = "cancelling";
                j.sequence += 1
            }
        }
        (reply, (j.scan_job.id > 0).then(|| j.scan_job.clone()))
    };
    let last = wumode_core::service::last(&d.dir).map_err(|_| "无法读取上次完整结果")?;
    let mut j = d.job.lock().unwrap();
    if call(&mut j, br#"{"action":"status"}"#).epoch != reply.epoch
        || j.scan_job.id != job.as_ref().map_or(0, |t| t.id)
    {
        return Err("状态已变化，请刷新".into());
    }
    Ok(Status { reply, job, last })
}
#[cfg(feature = "smoke")]
pub(super) fn exercise(d: &Arc<Desktop>, root: &std::path::Path) -> wumode_core::Result<bool> {
    let before = inspect(d, r#"{"action":"start"}"#, None)?;
    let epoch = before.reply.epoch;
    let status = format!(r#"{{"action":"status","epoch":{epoch}}}"#);
    let restart = format!(r#"{{"action":"restart","epoch":{epoch}}}"#);
    let expected = before.last.ok_or("no previous run")?.id;
    let grant = Grant::local(root, std::slice::from_ref(&d.dir), true)?;
    begin_scan(d.clone(), worker_image()?, grant, false, None)?;
    let current = inspect(d, r#"{"action":"status"}"#, None)?;
    let id = current.job.ok_or("no job")?.id;
    if current.reply.state != "busy"
        || inspect(d, &restart, None)?.reply.code != "busy"
        || inspect(d, r#"{"action":"status","epoch":0}"#, Some(id)).is_ok()
        || inspect(d, &status, Some(id + 1)).is_ok()
    {
        return Ok(false);
    }
    inspect(d, &status, Some(id))?;
    for _ in 0..200 {
        if d.job.lock().unwrap().grant.is_none() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    let result = inspect(d, r#"{"action":"status"}"#, None)?;
    Ok(result.reply.state == "ready"
        && result
            .job
            .is_some_and(|t| t.id == id && t.state == "cancelled")
        && result.last.is_some_and(|s| s.id == expected))
}
