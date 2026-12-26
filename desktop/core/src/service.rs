//! Local status protocol. Sessions never confer a file, command, or configuration grant.
use serde::{Deserialize, Serialize};
use std::io::{self, BufRead, Write};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    action: String,
    epoch: Option<u64>,
}
#[derive(Default)]
pub struct Service {
    epoch: u64,
    online: bool,
}
#[derive(Serialize, Debug)]
pub struct Reply {
    pub code: &'static str,
    pub state: &'static str,
    pub epoch: u64,
    pub actions: &'static [&'static str],
    #[serde(skip_serializing_if = "Option::is_none")]
    pub instances: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workspace: Option<serde_json::Value>,
}
const OFF: &[&str] = &["health", "status", "capabilities", "start"];
const ON: &[&str] = &[
    "health",
    "status",
    "capabilities",
    "restart",
    "stop",
    "instances",
    "instances_refresh",
    "workspace_trees",
    "workspace_sessions",
    "workspace_hub",
    "workspace_access",
    "workspace_pulls",
    "workspace_pulls_shared",
    "decision_seen",
    "decision_later",
    "decision_restore",
    "token_meter",
];
#[derive(Serialize, Debug)]
pub struct Snapshot {
    pub id: i64,
    pub started: i64,
    pub files: u64,
    pub bytes: u64,
}
pub fn last(dir: &std::path::Path) -> crate::Result<Option<Snapshot>> {
    use rusqlite::OptionalExtension;
    Ok(crate::store::control(dir)?.query_row("SELECT id,started,files,bytes FROM scans WHERE status='complete' AND errors=0 AND offline=0 ORDER BY id DESC LIMIT 1",[],|r|Ok(Snapshot{id:r.get(0)?,started:r.get(1)?,files:r.get(2)?,bytes:r.get(3)?})).optional()?)
}
impl Service {
    pub fn access_query(&self, raw: &[u8]) -> Option<crate::tools::bridge::workspace::Target> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Access {
            action: String,
            epoch: u64,
            target: crate::tools::bridge::workspace::Target,
        }
        if !self.online || raw.len() > 4096 {
            return None;
        }
        let q: Access = serde_json::from_slice(raw).ok()?;
        (q.action == "workspace_access" && q.epoch == self.epoch && q.target.valid())
            .then_some(q.target)
    }
    // Keep preference writes separate from ordinary two-field read frames.
    pub fn decision_update(&self, raw: &[u8]) -> Option<(String, String)> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Marker {
            action: String,
            epoch: u64,
            token: String,
        }
        if !self.online || raw.len() > 4096 {
            return None;
        }
        let m: Marker = serde_json::from_slice(raw).ok()?;
        (m.epoch == self.epoch
            && matches!(
                m.action.as_str(),
                "decision_seen" | "decision_later" | "decision_restore"
            )
            && m.token.len() == 64
            && m.token.bytes().all(|b| b.is_ascii_hexdigit()))
        .then_some((m.action, m.token))
    }
    /// Sensitive local operations use a separate strict envelope. Never extend
    /// the generic request shape to accept a path or model configuration.
    pub fn meter_query(&self, raw: &[u8]) -> Option<serde_json::Value> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Meter {
            action: String,
            epoch: u64,
            request: serde_json::Value,
        }
        if !self.online || raw.len() > 4096 {
            return None;
        }
        let m: Meter = serde_json::from_slice(raw).ok()?;
        (m.action == "token_meter" && m.epoch == self.epoch && m.request.is_object())
            .then_some(m.request)
    }
    // A counter alone repeats after process restart. Keep the token exactly
    // representable by JS and leave state unchanged on entropy failure.
    fn rotate(&mut self, online: bool) -> &'static str {
        let Ok(bytes) = crate::delegation::nonce() else {
            return "unavailable";
        };
        let next = u64::from_be_bytes(bytes[8..].try_into().unwrap()) & ((1 << 53) - 1);
        if next == 0 || next == self.epoch {
            return "unavailable";
        }
        self.epoch = next;
        self.online = online;
        "ok"
    }
    pub fn bound_status(&self, raw: &[u8]) -> bool {
        self.online
            && serde_json::from_slice::<Request>(raw)
                .is_ok_and(|r| r.action == "status" && r.epoch == Some(self.epoch))
    }
    pub fn workspace_query(&self, raw: &[u8]) -> Option<&'static str> {
        if !self.online || raw.len() > 4096 {
            return None;
        }
        let q = serde_json::from_slice::<Request>(raw).ok()?;
        if q.epoch != Some(self.epoch) {
            return None;
        }
        match q.action.as_str() {
            "workspace_trees" => Some("trees"),
            "workspace_sessions" => Some("sessions"),
            "workspace_hub" => Some("hub"),
            "workspace_pulls" => Some("pulls"),
            "workspace_pulls_shared" => Some("pulls_shared"),
            _ => None,
        }
    }
    pub fn instance_query(&self, raw: &[u8]) -> Option<bool> {
        let q = serde_json::from_slice::<Request>(raw).ok()?;
        if !self.online || q.epoch != Some(self.epoch) || raw.len() > 4096 {
            return None;
        }
        match q.action.as_str() {
            "instances" => Some(false),
            "instances_refresh" => Some(true),
            _ => None,
        }
    }
    pub fn call(&mut self, raw: &[u8], busy: bool) -> Reply {
        let code = if raw.len() > 4096 {
            "too_large"
        } else if self.decision_update(raw).is_some() {
            "ok"
        } else if let Ok(q) = serde_json::from_slice::<Request>(raw) {
            match q.action.as_str() {
                "health" | "status" | "capabilities" if q.epoch.is_none() => "ok",
                "start" if q.epoch.is_none() => {
                    if self.online {
                        "ok"
                    } else {
                        self.rotate(true)
                    }
                }
                "health"
                | "status"
                | "capabilities"
                | "stop"
                | "restart"
                | "instances"
                | "instances_refresh"
                | "workspace_trees"
                | "workspace_sessions"
                | "workspace_hub"
                | "workspace_pulls"
                | "workspace_pulls_shared" => {
                    if !self.online || q.epoch != Some(self.epoch) {
                        "stale_endpoint"
                    } else if q.action == "stop" || q.action == "restart" {
                        if busy {
                            "busy"
                        } else {
                            self.rotate(q.action == "restart")
                        }
                    } else {
                        "ok"
                    }
                }
                "startup" | "cancel" | "scan" | "snapshot" | "job" => "native_only",
                _ => "unknown_action",
            }
        } else {
            "invalid_request"
        };
        Reply {
            instances: None,
            workspace: None,
            code,
            epoch: self.epoch,
            state: if !self.online {
                "offline"
            } else if busy {
                "busy"
            } else {
                "ready"
            },
            actions: if self.online { ON } else { OFF },
        }
    }
}
/// One bounded line per request. Drain oversized frames without buffering the rest.
pub fn serve(
    mut input: impl BufRead,
    mut output: impl Write,
    mut call: impl FnMut(&[u8]) -> Reply,
) -> io::Result<()> {
    let mut frame = Vec::with_capacity(4097);
    loop {
        let b = input.fill_buf()?;
        if b.is_empty() && frame.is_empty() {
            return Ok(());
        }
        let n = b.iter().position(|&x| x == b'\n').unwrap_or(b.len());
        let eof = b.is_empty();
        let end = n < b.len();
        frame.extend_from_slice(&b[..n.min(4097 - frame.len())]);
        input.consume(n + usize::from(end));
        if end || eof {
            serde_json::to_writer(&mut output, &call(&frame))?;
            output.write_all(b"\n")?;
            output.flush()?;
            frame.clear();
            if eof {
                return Ok(());
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn workspace_reads_require_fresh_epoch_and_accept_no_paths() {
        let mut service = Service::default();
        let epoch = service.call(br#"{"action":"start"}"#, false).epoch;
        for source in ["trees", "sessions", "hub", "pulls", "pulls_shared"] {
            let mut query =
                serde_json::json!({"action":format!("workspace_{source}"),"epoch":epoch});
            let bytes = serde_json::to_vec(&query).unwrap();
            assert_eq!(service.workspace_query(&bytes), Some(source));
            assert_eq!(service.call(&bytes, false).code, "ok");
            query["path"] = "foreign".into();
            assert!(
                service
                    .workspace_query(query.to_string().as_bytes())
                    .is_none()
            );
        }
        service.call(
            format!(r#"{{"action":"restart","epoch":{epoch}}}"#).as_bytes(),
            false,
        );
        let stale = format!(r#"{{"action":"workspace_pulls","epoch":{epoch}}}"#);
        assert!(service.workspace_query(stale.as_bytes()).is_none());
        assert_eq!(service.call(stale.as_bytes(), false).code, "stale_endpoint");
    }
    #[test]
    fn failed_runs_do_not_hide_last_success() -> crate::Result<()> {
        let d = tempfile::tempdir()?;
        assert!(last(d.path())?.is_none());
        let c = crate::store::control(d.path())?;
        c.execute(
            "INSERT INTO scans(status,started,files) VALUES('complete',500,23)",
            [],
        )?;
        c.execute(
            "INSERT INTO scans(status,started,files,errors) VALUES('complete',600,1,1)",
            [],
        )?;
        assert_eq!(last(d.path())?.unwrap().started, 500);
        crate::store::recover(d.path())?;
        assert_eq!(crate::history(d.path())?[0].status, "partial");
        for _ in 0..55 {
            c.execute(
                "INSERT INTO scans(status) VALUES('interrupted'),('cancelled')",
                [],
            )?;
        }
        let snapshot = last(d.path())?.unwrap();
        assert_eq!((snapshot.started, snapshot.files), (500, 23));
        Ok(())
    }
    #[test]
    fn stdin_edges() -> io::Result<()> {
        let mut s = Service::default();
        let payload = format!(
            "{{\n{}\n{{\"action\":\"bad\"}}\n{{\"action\":\"scan\"}}\n{{\"action\":\"status\",\"root\":\"private\"}}\n{{\"action\":\"health\"}}",
            "x".repeat(90000)
        );
        let mut out = Vec::new();
        serve(
            io::BufReader::with_capacity(19, payload.as_bytes()),
            &mut out,
            |b| s.call(b, false),
        )?;
        let result = String::from_utf8(out).unwrap();
        assert!(!result.contains("private"));
        let codes: Vec<_> = result
            .lines()
            .map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap()["code"].clone())
            .collect();
        assert_eq!(
            codes,
            [
                "invalid_request",
                "too_large",
                "unknown_action",
                "native_only",
                "invalid_request",
                "ok"
            ]
        );
        Ok(())
    }
    #[test]
    fn instances_only_accept_current_epoch_without_extra_params() {
        let mut s = Service::default();
        let epoch = s.call(br#"{"action":"start"}"#, false).epoch;
        let payload = |action: &str| {
            serde_json::to_vec(&serde_json::json!({"action":action,"epoch":epoch})).unwrap()
        };
        assert_eq!(s.instance_query(&payload("instances")), Some(false));
        assert_eq!(s.instance_query(&payload("instances_refresh")), Some(true));
        let extra = serde_json::json!({"action":"instances","epoch":epoch,"project":"other"});
        assert_eq!(s.instance_query(extra.to_string().as_bytes()), None);
        s.call(&payload("restart"), false);
        assert_eq!(s.instance_query(&payload("instances")), None);
    }

    #[test]
    fn concurrent_lifecycle() {
        let s = std::sync::Mutex::new(Service::default());
        let tokens = std::thread::scope(|scope| {
            let jobs: Vec<_> = (0..8)
                .map(|_| {
                    scope.spawn(|| {
                        s.lock()
                            .unwrap()
                            .call(br#"{"action":"start"}"#, false)
                            .epoch
                    })
                })
                .collect();
            jobs.into_iter()
                .map(|j| j.join().unwrap())
                .collect::<Vec<_>>()
        });
        let first = tokens[0];
        assert!(first > 0 && first < 1 << 53 && tokens.iter().all(|&x| x == first));
        let mut s = s.into_inner().unwrap();
        let frame = |action: &str, epoch: u64| {
            serde_json::to_vec(&serde_json::json!({ "action": action,"epoch":epoch })).unwrap()
        };
        let restart = frame("restart", first);
        assert_eq!(s.call(&restart, true).code, "busy");
        assert!(s.bound_status(&frame("status", first)));
        let second = s.call(&restart, false).epoch;
        assert_ne!(first, second);
        assert_eq!(s.call(&restart, false).code, "stale_endpoint");
        assert_eq!(s.call(&frame("stop", second), false).state, "offline");
        assert_eq!(
            s.call(&frame("status", second), false).code,
            "stale_endpoint"
        );
        let mut fresh = Service::default();
        assert_eq!(
            fresh.call(br#"{"action":"health"}"#, false).state,
            "offline"
        );
        assert_eq!(fresh.call(br#"{"action":"start"}"#, false).state, "ready");
        assert_eq!(fresh.call(br#"{"action":"status"}"#, true).state, "busy");
        for old in [first, second] {
            assert!(!fresh.bound_status(&frame("status", old)));
            assert_eq!(
                fresh.call(&frame("stop", old), false).code,
                "stale_endpoint"
            );
        }
    }
}
