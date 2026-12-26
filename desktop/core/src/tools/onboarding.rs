//! Project selection never writes a checkout. Only a separate, confirmed
//! directory operation is forwarded to the CLI, which owns config and locks.
use super::{
    bridge::{CLIENT_SHA256, valid},
    package::{Pins, profile},
    process::{Run, environment},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{path::Path, time::Duration};

pub type Result<T> = std::result::Result<T, &'static str>;

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct Project {
    pub project_id: String,
    pub workspace_id: String,
    pub device_id: String,
    pub origin: String,
    pub use_device_flag: bool,
    pub business_access: bool,
    pub access_pending: bool,
    #[serde(skip_deserializing)]
    pub name: Option<String>,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct Binding {
    pub project_id: String,
    pub origin: String,
}

fn trusted_origin(raw: &str) -> bool {
    url::Url::parse(raw)
        .is_ok_and(|u| u.scheme() == "https" && u.origin().ascii_serialization() == raw)
}

fn clean(raw: &Value) -> Result<&str> {
    raw.as_str()
        .filter(|v| {
            !v.trim().is_empty()
                && v.len() <= 512
                && !v.chars().any(|c| {
                    c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
                })
        })
        .ok_or("invalid")
}

fn invoke(thread: &str, cwd: &Path, args: &[&str]) -> Result<Value> {
    let home = profile().map_err(|_| "client")?;
    let image = crate::names::cli_image(&home);
    let mut pins = Pins::default();
    pins.file(&image, CLIENT_SHA256).map_err(|_| "client")?;
    pins.dir(cwd).map_err(|_| "directory")?;
    let mut env = environment(&home).map_err(|_| "client")?;
    env.insert("CODEX_THREAD_ID".into(), thread.into());
    let out = Run {
        image: &image,
        cwd,
        env,
        args,
        input: b"",
        single_process: false,
        timeout: Duration::from_secs(45),
    }
    .execute(|_| Ok(()), || true)
    .map_err(|_| "unavailable")?;
    crate::unique::check(&out.stdout).map_err(|_| "invalid")?;
    let value: Value = serde_json::from_slice(&out.stdout).map_err(|_| "unsupported")?;
    if out.code == 0 && out.diagnostics == 0 {
        return Ok(value);
    }
    Err(match value["status"].as_str() {
        Some("offline") => "offline",
        Some("binding_changed" | "binding_exists" | "invalid_config") => "changed",
        Some("active_ticket" | "active_execution" | "active_execution_unknown") => "active",
        Some("missing_scopes" | "denied" | "unauthorized") => "restricted",
        Some("credential_inactive") => "inactive",
        Some("access_pending") => "pending",
        _ => "unavailable",
    })
}

pub fn thread() -> Result<String> {
    crate::model_settings::assistant::id().map_err(|_| "client")
}

// An empty route array alone never proves that the workspace has no projects.
fn empty_reason(d: &Value) -> &'static str {
    let f = &d["failures"];
    if f["timeout"].as_u64().unwrap_or(0) > 0 || f["probe_failed"].as_u64().unwrap_or(0) > 0 {
        "offline"
    } else if f["revoked_or_invalid"].as_u64().unwrap_or(0) > 0 {
        "inactive"
    } else if f["access_denied"].as_u64().unwrap_or(0) > 0 {
        "restricted"
    } else if d["state"] == "unconfigured" {
        "unconfigured"
    } else {
        "unavailable"
    }
}

fn parse_routes(value: Value) -> Result<Vec<Project>> {
    let rows: Vec<Project> = serde_json::from_value(value).map_err(|_| "invalid")?;
    let mut seen = std::collections::BTreeSet::new();
    for row in &rows {
        if !valid(&row.project_id)
            || !valid(&row.workspace_id)
            || !valid(&row.device_id)
            || !trusted_origin(&row.origin)
            || !seen.insert((&row.device_id, &row.project_id))
        {
            return Err("invalid");
        }
    }
    Ok(rows)
}

pub fn list(thread: &str) -> Result<Vec<Project>> {
    let dir = tempfile::tempdir().map_err(|_| "directory")?;
    let rows = parse_routes(invoke(
        thread,
        dir.path(),
        &["projects", "--access-read-only"],
    )?)?;
    if rows.is_empty() {
        return Err(empty_reason(&invoke(
            thread,
            dir.path(),
            &["projects", "--diagnostics"],
        )?));
    }
    Ok(rows)
}

impl Project {
    pub fn same(&self, other: &Self) -> bool {
        self.device_id == other.device_id
            && self.project_id == other.project_id
            && self.workspace_id == other.workspace_id
            && self.origin == other.origin
            && self.use_device_flag == other.use_device_flag
    }

    fn args<'a>(&'a self, command: &'a str) -> Vec<&'a str> {
        let mut args = vec![];
        if self.use_device_flag {
            args.extend(["--device", self.device_id.as_str()]);
        }
        args.extend(["--project", self.project_id.as_str(), command]);
        args
    }

    fn identity(&self, reply: &Value) -> bool {
        reply["device_id"] == self.device_id
            && reply["context"]["project_id"] == self.project_id
            && reply["context"]["workspace_id"] == self.workspace_id
    }

    fn check(&self, thread: &str, status: &Value, caps: &Value) -> Result<()> {
        if !self.identity(status)
            || !self.identity(caps)
            || status["native_id"] != thread
            || status["agent"] != "codex"
            || status["authorization"] != "authorized"
            || !status["session_id"].as_str().is_some_and(valid)
            || caps["session_id"] != status["session_id"]
            || status["context"]["business_access"] != self.business_access
            || status["context"]["access_pending"] != self.access_pending
        {
            return Err("changed");
        }
        if !caps["context"]["actor_id"].as_str().is_some_and(valid) {
            return Err("changed");
        }
        if caps["context"]["protocol_version"] != 1
            || status["context"]["capabilities_version"] != 1
        {
            return Err("unsupported");
        }
        match caps["context"]["operations"]["board.overview"]["status"].as_str() {
            Some("available") => Ok(()),
            Some("denied") => Err("restricted"),
            _ => Err("unavailable"),
        }
    }

    fn name_for(&self, view: &Value) -> Result<String> {
        if view["device_id"] != self.device_id || view["context"]["ID"] != self.project_id {
            return Err("changed");
        }
        Ok(clean(&view["context"]["Name"])?.to_owned())
    }

    /// Resolve a label for display only. Selection still requires verify().
    pub fn label(&self, thread: &str) -> Result<String> {
        let tmp = tempfile::tempdir().map_err(|_| "directory")?;
        self.name_for(&invoke(thread, tmp.path(), &self.args("overview"))?)
    }

    pub fn verify(&self, thread: &str, sync: bool) -> Result<String> {
        let tmp = tempfile::tempdir().map_err(|_| "directory")?;
        self.inspect(thread, sync, |op| {
            invoke(thread, tmp.path(), &self.args(op))
        })
    }
    fn inspect(
        &self,
        thread: &str,
        sync: bool,
        mut read: impl FnMut(&str) -> Result<Value>,
    ) -> Result<String> {
        let caps = read("capabilities")?;
        let status = read("status")?;
        self.check(thread, &status, &caps)?;
        let view = read("overview")?;
        if view["session_id"] != status["session_id"] {
            return Err("changed");
        }
        let name = self.name_for(&view)?;
        if sync {
            if !self.business_access || !self.access_pending {
                return Err("changed");
            }
            if read("sync-access")?["device_id"] != self.device_id {
                return Err("changed");
            }
        }
        Ok(name)
    }

    fn apply_args<'a>(&'a self, old: Option<&'a Binding>, unlink: bool) -> Result<Vec<&'a str>> {
        let mut args = self.args("init");
        args.extend(["--non-interactive", "--project-id", &self.project_id]);
        match old {
            Some(b) if b.origin != self.origin => return Err("changed"),
            Some(b) if unlink && b.project_id == self.project_id => args.push("--unlink"),
            _ if unlink => return Err("changed"),
            Some(b) if b.project_id != self.project_id => {
                args.extend(["--relink", "--expected-project-id", &b.project_id])
            }
            Some(_) => return Err("bound"),
            None => {}
        }
        Ok(args)
    }

    pub fn apply(
        &self,
        thread: &str,
        cwd: &Path,
        old: Option<&Binding>,
        unlink: bool,
    ) -> Result<Option<Binding>> {
        if binding(thread, cwd)?.as_ref() != old {
            return Err("changed");
        }
        let reply = invoke(thread, cwd, &self.apply_args(old, unlink)?)?;
        let current = binding(thread, cwd).map_err(|_| "unconfirmed")?;
        if unlink {
            if reply["status"] != "unlinked" || current.is_some() {
                return Err("unconfirmed");
            }
        } else if reply["status"] != "ready"
            || reply["project_id"] != self.project_id
            || reply["hub_url"] != self.origin
            || !current
                .as_ref()
                .is_some_and(|b| b.project_id == self.project_id && b.origin == self.origin)
        {
            return Err("unconfirmed");
        }
        Ok(current)
    }
}

pub fn binding(thread: &str, cwd: &Path) -> Result<Option<Binding>> {
    let result = invoke(thread, cwd, &["init", "--show-binding"])?;
    match result["status"].as_str() {
        Some("unbound") => Ok(None),
        Some("bound") => {
            let project_id = clean(&result["project_id"])?;
            let origin = clean(&result["hub_url"])?;
            if !valid(project_id) || !trusted_origin(origin) {
                return Err("invalid");
            }
            Ok(Some(Binding {
                project_id: project_id.into(),
                origin: origin.into(),
            }))
        }
        _ => Err("changed"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    const PROJECT: &str = "11111111-1111-4111-8111-111111111111";
    const WORK: &str = "22222222-2222-4222-8222-222222222222";
    const DEVICE: &str = "33333333-3333-4333-8333-333333333333";
    const SESSION: &str = "44444444-4444-4444-8444-444444444444";
    fn row() -> Value {
        json!({"project_id":PROJECT,"workspace_id":WORK,"device_id":DEVICE,"origin":"https://hub.example","business_access":true,"access_pending":true,"use_device_flag":true,"name":"unverified"})
    }
    fn project() -> Project {
        parse_routes(json!([row()])).unwrap().pop().unwrap()
    }
    fn reply(op: &str) -> Value {
        let mut r = json!({"device_id":DEVICE,"session_id":SESSION,"authorization":"authorized","agent":"codex","native_id":"chat","context":{"workspace_id":WORK,"project_id":PROJECT,"capabilities_version":1,"business_access":true,"access_pending":true}});
        match op {
            "status" => {}
            "capabilities" => {
                let c = &mut r["context"];
                c["actor_id"] = SESSION.into();
                c["protocol_version"] = 1.into();
                c["operations"] = json!({"board.overview":{"status":"available"}});
            }
            "overview" => r["context"] = json!({"ID":PROJECT,"Name":"Example"}),
            "sync-access" => return json!({"device_id":DEVICE}),
            _ => panic!("unexpected command {op}"),
        }
        r
    }
    #[test]
    fn rejects_ambiguous_routes_and_untrusted_origins() {
        assert!(project().name.is_none());
        assert!(parse_routes(json!([row(), row()])).is_err());
        for (key, value) in [
            ("workspace_id", ""),
            ("origin", "http://hub.example"),
            ("origin", "https://hub.example/p"),
            ("origin", "https://other@hub.example"),
            ("project_id", "name"),
        ] {
            let mut p = row();
            p[key] = value.into();
            assert_eq!(parse_routes(json!([p])), Err("invalid"));
        }
    }
    #[test]
    fn empty_does_not_infer_absent_projects() {
        for (d, expected) in [
            (json!({"state":"unconfigured"}), "unconfigured"),
            (
                json!({"state":"unconfigured","failures":{"timeout":1}}),
                "offline",
            ),
            (json!({"failures":{"revoked_or_invalid":1}}), "inactive"),
            (json!({"failures":{"access_denied":1}}), "restricted"),
            (json!({}), "unavailable"),
        ] {
            assert_eq!(empty_reason(&d), expected);
        }
    }
    #[test]
    fn retry_on_original_route_without_creation_or_binding() {
        let p = project();
        let mut calls = vec![];
        for (sync, fail) in [(false, false), (true, true), (true, false)] {
            calls.clear();
            let result = p.inspect("chat", sync, |op| {
                calls.push(op.to_owned());
                if op == "sync-access" && fail {
                    return Err("offline");
                }
                Ok(reply(op))
            });
            assert_eq!(
                result,
                if fail {
                    Err("offline")
                } else {
                    Ok("Example".into())
                }
            );
            assert_eq!(&calls[..3], ["capabilities", "status", "overview"]);
            assert_eq!(&calls[3..], if sync { &["sync-access"][..] } else { &[] });
        }
        assert_eq!(
            p.args("sync-access"),
            ["--device", DEVICE, "--project", PROJECT, "sync-access"]
        );
    }
    #[test]
    fn mismatch_or_denial_stops_before_sync() {
        for (op, path) in [
            ("status", "/native_id"),
            ("status", "/context/access_pending"),
            ("status", "/context/workspace_id"),
            ("status", "/context/capabilities_version"),
            ("capabilities", "/device_id"),
            ("capabilities", "/context/operations/board.overview/status"),
            ("overview", "/session_id"),
            ("overview", "/context/ID"),
            ("overview", "/context/Name"),
        ] {
            assert!(
                project()
                    .inspect("chat", true, |actual| {
                        assert_ne!(actual, "sync-access");
                        let mut v = reply(actual);
                        if op == actual {
                            *v.pointer_mut(path).unwrap() = Value::Null;
                        }
                        Ok(v)
                    })
                    .is_err()
            );
        }
    }
    #[test]
    fn legacy_project_can_be_selected_but_not_synced() {
        let mut p = project();
        p.business_access = false;
        let read = |op: &str| {
            assert_ne!(op, "sync-access");
            let mut r = reply(op);
            if op == "status" {
                r["context"]["business_access"] = false.into();
            }
            Ok(r)
        };
        assert!(p.inspect("chat", false, read).is_ok());
        assert_eq!(p.inspect("chat", true, read), Err("changed"));
    }
    #[test]
    fn confirmed_local_changes_require_exact_old_binding() {
        let p = project();
        let mut old = Binding {
            origin: p.origin.clone(),
            project_id: WORK.into(),
        };
        let mut expected = p.args("init");
        expected.extend(["--non-interactive", "--project-id", PROJECT]);
        assert_eq!(p.apply_args(None, false).unwrap(), expected);
        assert_eq!(p.apply_args(None, true), Err("changed"));
        assert_eq!(p.apply_args(Some(&old), true), Err("changed"));
        assert_eq!(
            &p.apply_args(Some(&old), false).unwrap()[expected.len()..],
            ["--relink", "--expected-project-id", WORK]
        );
        old.project_id = PROJECT.into();
        assert_eq!(p.apply_args(Some(&old), false), Err("bound"));
        expected.push("--unlink");
        assert_eq!(p.apply_args(Some(&old), true).unwrap(), expected);
        old.origin = "https://another.example".into();
        assert_eq!(p.apply_args(Some(&old), true), Err("changed"));
        assert_eq!(p.apply_args(Some(&old), false), Err("changed"));
    }
}
