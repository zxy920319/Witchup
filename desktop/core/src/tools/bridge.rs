//! Native Agent read-back through the existing Client. No vault dispatch,
//! account switching, Skill lifecycle mutation, or generic RPC.
use super::{
    package::{Pins, profile},
    process::Run,
};
use crate::Result;
use serde_json::{Value, json};
use std::time::Duration;

#[derive(Clone, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Binding {
    device_id: String,
    project_id: String,
    session_id: String,
    ticket_id: String,
    execution_id: String,
    snapshot_id: String,
    row_version: u64,
}

fn valid(s: &str) -> bool {
    s.len() == 36
        && s != "00000000-0000-0000-0000-000000000000"
        && s.bytes().enumerate().all(|(i, b)| {
            if [8, 13, 18, 23].contains(&i) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit() && !b.is_ascii_uppercase()
            }
        })
}
impl Binding {
    pub fn parse(b: &[u8]) -> Result<Self> {
        if b.len() > 1024 {
            return Err("oversized binding".into());
        }
        let a: Self = serde_json::from_slice(b).map_err(|_| "invalid binding")?;
        if a.row_version == 0
            || [
                &a.device_id,
                &a.project_id,
                &a.session_id,
                &a.ticket_id,
                &a.execution_id,
                &a.snapshot_id,
            ]
            .iter()
            .any(|x| !valid(x))
        {
            return Err("invalid identity".into());
        }
        Ok(a)
    }
    fn same(&self, v: &Value) -> bool {
        v["codex_device"] == true
            && v["device_id"] == self.device_id
            && v["session_id"] == self.session_id
    }
    fn status(&self, v: &Value) -> bool {
        let c = &v["context"];
        self.same(v)&&c["project_id"]==self.project_id&&c["access_pending"]==false&&c["unified_device"]==true
        &&c["project_scopes"]["read"]==true&&c["project_scopes"]["execution:report"]==true
        // Only this observed non-expiring grant profile is supported here.
        &&c["expires_at"]=="9999-12-31T00:00:00Z"
    }
    fn current(&self, v: &Value) -> bool {
        let c = &v["context"];
        self.same(v)
            && v["ticket_id"] == self.ticket_id
            && v["snapshot_id"] == self.snapshot_id
            && v["execution_id"] == self.execution_id
            && v["row_version"] == self.row_version
            && v["state"] == "in_progress"
            && v["assigned_to_caller"] == true
            && c["ticket"]["project_id"] == self.project_id
            && c["ticket"]["id"] == self.ticket_id
            && c["ready"] == true
            && c["charter_changed_since_start"] == false
    }
    /// Read-only, from a trusted native host. A match never grants execution.
    pub fn reconcile(&self) -> Result<()> {
        let home = profile()?;
        let image = home.join(r".local\bin\witchup.exe");
        let mut pins = Pins::default();
        pins.file(
            &image,
            "3bee0bff973ec86a913893c09918433b0b36c3ef551cc7aefcb1a02073633902",
        )?;
        let cwd = tempfile::tempdir()?;
        pins.dir(cwd.path())?;
        let mut env = super::process::environment(&home)?;
        env.insert(
            "CODEX_THREAD_ID".into(),
            std::env::var("CODEX_THREAD_ID").map_err(|_| "native session missing")?,
        );
        let query = |op: &str, input: &[u8]| -> Result<Value> {
            let result = Run {
                image: &image,
                cwd: cwd.path(),
                env: env.clone(),
                args: &[
                    "--device",
                    &self.device_id,
                    "--project",
                    &self.project_id,
                    op,
                ],
                input,
                timeout: Duration::from_secs(30),
            }
            .execute(|_| Ok(()), || true)?;
            if result.code != 0 || result.diagnostics > 0 {
                return Err("client unavailable or diagnostic".into());
            }
            serde_json::from_slice(&result.stdout).map_err(|_| "invalid client reply".into())
        };
        if !self.status(&query("status", b"")?) {
            return Err("grant mismatch".into());
        }
        if !self.current(&query(
            "context",
            &serde_json::to_vec(&json!({"ticket_id":self.ticket_id}))?,
        )?) {
            return Err("execution mismatch".into());
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_injected_or_empty_identity() {
        assert!(!valid("--project"));
        assert!(!valid("00000000-0000-0000-0000-000000000000"));
        assert!(!valid("cccccccc-cccc-cccc-cccc-ccccccccccc "));
        assert!(Binding::parse(&[0; 1025]).is_err());
    }
}
