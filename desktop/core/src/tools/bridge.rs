//! Native Agent read-back and bounded progress through the existing Client.
//! No vault dispatch, account switching, claim/start/complete or generic RPC.
use super::{
    package::{Pins, profile},
    process::Run,
};
use crate::Result;
use serde_json::{Value, json};
use std::time::Duration;

#[derive(Debug)]
struct Mismatch;
impl std::fmt::Display for Mismatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("execution mismatch")
    }
}
impl std::error::Error for Mismatch {}

#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Observation {
    Checking,
    Matched,
    Mismatch,
    Unavailable,
}
/// A point-in-time display value only. No operation accepts this as a grant.
pub fn observe(input: &[u8]) -> Observation {
    match Binding::parse(input).and_then(|b| b.reconcile()) {
        Ok(()) => Observation::Matched,
        Err(e) if e.is::<Mismatch>() => Observation::Mismatch,
        Err(_) => Observation::Unavailable,
    }
}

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

pub fn observe_handoff(input: &[u8]) -> Observation {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Receipt {
        sender: String,
        binding: Value,
    }
    let verify = || -> Result<()> {
        if input.len() > 1536 {
            return Err("oversized".into());
        }
        crate::unique::check(input).map_err(|_| "ambiguous")?;
        let r: Receipt = serde_json::from_slice(input)?;
        let b = Binding::parse(&serde_json::to_vec(&r.binding)?)?;
        if !valid(&r.sender) || r.sender == b.session_id {
            return Err(Mismatch.into());
        }
        b.exchange(None, None, true, true).map(|_| ())
    };
    match verify() {
        Ok(()) => Observation::Matched,
        Err(e) if e.is::<Mismatch>() => Observation::Mismatch,
        Err(_) => Observation::Unavailable,
    }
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
pub(super) type Dependencies = std::collections::BTreeMap<String, String>;
fn dependencies(c: &Value) -> Result<Dependencies> {
    let expected = c["ticket"]["definition"]["depends_on_ids"]
        .as_array()
        .ok_or("missing dependencies")?;
    let actual = c["dependencies"].as_array().ok_or("missing completions")?;
    let mut results = Dependencies::new();
    let mut completions = std::collections::HashSet::new();
    if c["leaf"] != true || c["ready"] != true || expected.len() != actual.len() {
        return Err("not ready".into());
    }
    for dep in expected {
        let id = dep
            .as_str()
            .filter(|v| valid(v))
            .ok_or("missing dependency")?;
        let row = actual
            .iter()
            .find(|r| r["ticket_id"] == id)
            .ok_or("missing dependency")?;
        let completion = row["completion_id"]
            .as_str()
            .filter(|v| valid(v))
            .ok_or("missing completion")?;
        if row["state"] != "done"
            || !completions.insert(completion)
            || results
                .insert(id.to_owned(), completion.to_owned())
                .is_some()
        {
            return Err("unconfirmed dependency".into());
        }
    }
    Ok(results)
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
        // Only this observed non-expiring grant profile is supported here.
        self.same(v)
            && c["project_id"] == self.project_id
            && c["access_pending"] == false
            && c["unified_device"] == true
            && c["project_scopes"]["read"] == true
            && c["project_scopes"]["execution:report"] == true
            && c["expires_at"] == "9999-12-31T00:00:00Z"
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
    fn received(&self, v: &Value) -> bool {
        self.same(v)
            && v["ticket_id"] == self.ticket_id
            && v["snapshot_id"] == self.snapshot_id
            && self
                .row_version
                .checked_add(1)
                .is_some_and(|n| v["row_version"] == n)
            && v["assigned_to_caller"] == true
            && v["state"] == "todo"
            && v["execution_id"].is_null()
            && v["context"]["ticket"]["project_id"] == self.project_id
            && v["context"]["ticket"]["id"] == self.ticket_id
    }
    /// Read-only, from a trusted native host. A match never grants execution.
    pub fn reconcile(&self) -> Result<()> {
        self.exchange(None, None, false, false).map(|_| ())
    }
    pub(super) fn report_counter(&self, request: [u8; 16]) -> Result<()> {
        let mut id = request;
        id[6] = (id[6] & 15) | 0x80;
        id[8] = (id[8] & 63) | 0x80;
        let raw = format!("{:032x}", u128::from_be_bytes(id));
        let key = format!(
            "{}-{}-{}-{}-{}",
            &raw[..8],
            &raw[8..12],
            &raw[12..16],
            &raw[16..20],
            &raw[20..]
        );
        self.exchange(Some(key), None, false, false).map(|_| ())
    }
    pub fn eligibility(&self) -> Result<usize> {
        self.results().map(|r| r.len())
    }
    pub(super) fn results(&self) -> Result<Dependencies> {
        self.exchange(None, None, true, false)
    }
    pub(super) fn transfer(
        &self,
        recipient: &str,
        id: &str,
        expected: &Dependencies,
    ) -> Result<()> {
        if !valid(recipient) || !valid(id) || recipient == self.session_id {
            return Err("invalid transfer".into());
        }
        self.exchange(None, Some((recipient, id, expected)), true, false)
            .map(|_| ())
    }
    fn exchange(
        &self,
        report: Option<String>,
        handoff: Option<(&str, &str, &Dependencies)>,
        check: bool,
        receiving: bool,
    ) -> Result<Dependencies> {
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
                single_process: false,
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
            crate::unique::check(&result.stdout).map_err(|_| "ambiguous client reply")?;
            serde_json::from_slice(&result.stdout).map_err(|_| "invalid client reply".into())
        };
        if !self.status(&query("status", b"")?) {
            return Err("grant mismatch".into());
        }
        let current = query(
            "context",
            &serde_json::to_vec(&json!({"ticket_id":self.ticket_id}))?,
        )?;
        if receiving {
            if !self.received(&current) {
                return Err(Mismatch.into());
            }
            return dependencies(&current["context"]);
        }
        if !self.current(&current) {
            return Err(Mismatch.into());
        }
        let results = if check {
            dependencies(&current["context"])?
        } else {
            Dependencies::new()
        };
        if let Some((recipient, id, expected)) = handoff {
            if expected != &results {
                return Err("dependency results changed".into());
            }
            let payload = json!({"ticket_id":self.ticket_id,"snapshot_id":self.snapshot_id,"execution_id":self.execution_id,"row_version":self.row_version,"request_id":id,"recipient_session_id":recipient,"summary":"桌面已核对本次受托进程停止及回执，请接收方复核当前快照和未验事项后再启动。"});
            let response = query("handoff", &serde_json::to_vec(&payload)?)?;
            if !self.same(&response)
                || response["ticket_id"] != self.ticket_id
                || response["state"] != "todo"
                || response["row_version"]
                    != self.row_version.checked_add(1).ok_or("invalid revision")?
            {
                return Err("handoff uncertain".into());
            }
        }
        if let Some(key) = report {
            let payload = json!({"ticket_id":self.ticket_id,"snapshot_id":self.snapshot_id,"execution_id":self.execution_id,"row_version":self.row_version,"request_id":key,
                "summary":"AC-8 / AC-23 本机 Rust Coordinator → Client → Hub 进度联调。Codex 只读单轮已返回符合约束的合成计数提案，退出 0，收到非终止性诊断事件。保留 unknown，未授权应用或交付，不重跑。此报告仅确认阶段进度，不代表业务验收。"});
            let v = query("report", &serde_json::to_vec(&payload)?)?;
            if !self.same(&v)
                || v["provenance"] != "agent_report"
                || v["ticket_id"] != self.ticket_id
                || v["execution_id"] != self.execution_id
                || v["snapshot_id"] != self.snapshot_id
                || v["row_version"] != self.row_version
                || v["state"] != "in_progress"
            {
                return Err("unconfirmed report".into());
            }
        }
        Ok(results)
    }
}
impl Binding {
    /// Local operation IDs are scoped to one Hub execution. They are never
    /// presented to the server as new attempts or as a remote lease.
    pub(super) fn fixture(
        &self,
        tool: super::Tool,
        sample: super::harness::Sample,
        digest: [u8; 32],
        expires: i64,
    ) -> Result<crate::coordinator::Intent> {
        use sha2::{Digest, Sha256};
        let key = |tag: &str, s: &str| -> [u8; 16] {
            Sha256::digest(format!("{tag}/{s}"))[..16]
                .try_into()
                .unwrap()
        };
        let op = format!(
            "{}/{}/{}/{}/{:?}",
            match sample {
                super::harness::Sample::Native if tool == super::Tool::Agy =>
                    "trusted-stream-input-v1",
                super::harness::Sample::Native => "trusted-one-shot-v1",
                super::harness::Sample::DshApi => "trusted-dsh-catalog-receipt-check-v1",
                super::harness::Sample::NativeStop => "trusted-cancel-v1",
                super::harness::Sample::Counter => "count-proposal",
                super::harness::Sample::Notices => "notice-audit",
                super::harness::Sample::Confirm => "notice-template-confirmation",
                super::harness::Sample::Literal => "native-sample",
            },
            self.project_id,
            self.ticket_id,
            self.execution_id,
            tool
        );
        let mut h = Sha256::new();
        h.update(self.session_id.as_bytes());
        h.update(digest);
        Ok(crate::coordinator::Intent {
            device: key("device", &self.device_id),
            request: key("request", &op),
            execution: key("local", &op),
            snapshot: key("snapshot", &self.snapshot_id),
            workspace: Sha256::digest(op).into(),
            digest: h.finalize().into(),
            lease: self.row_version.try_into()?,
            expires,
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recipient_must_own_exact_next_revision() {
        let id = "11111111-1111-4111-8111-111111111111";
        let b=Binding::parse(&serde_json::to_vec(&json!({"device_id":id,"project_id":id,"session_id":id,"ticket_id":id,"execution_id":id,"snapshot_id":id,"row_version":7})).unwrap()).unwrap();
        let reply = json!({"codex_device":true,"device_id":id,"session_id":id,"ticket_id":id,"snapshot_id":id,"assigned_to_caller":true,"state":"todo","row_version":8,"context":{"ticket":{"project_id":id,"id":id}}});
        assert!(b.received(&reply));
        let input = serde_json::to_vec(&json!({"sender":id,"binding":{
            "device_id":id,"project_id":id,"session_id":id,"ticket_id":id,
            "execution_id":id,"snapshot_id":id,"row_version":7
        }}))
        .unwrap();
        assert!(matches!(observe_handoff(&input), Observation::Mismatch));
        assert_eq!(
            b.transfer(id, id, &Dependencies::new())
                .unwrap_err()
                .to_string(),
            "invalid transfer"
        );
        for (k, v) in [
            ("session_id", json!("other")),
            ("snapshot_id", json!("changed")),
            ("execution_id", json!(id)),
            ("assigned_to_caller", json!(false)),
            ("row_version", json!(9)),
            ("state", json!("done")),
        ] {
            let mut changed = reply.clone();
            changed[k] = v;
            assert!(!b.received(&changed))
        }
    }
    #[test]
    fn dependency_results_must_match_exactly() {
        let id = "11111111-1111-4111-8111-111111111111";
        let mut c = json!({"leaf":true,"ready":true,"ticket":{"definition":{"depends_on_ids":[id]}},"dependencies":[{"ticket_id":id,"completion_id":id,"state":"done"}]});
        let initial = dependencies(&c).unwrap();
        assert_eq!(initial.len(), 1);
        c["dependencies"][0]["completion_id"] = json!("22222222-2222-4222-8222-222222222222");
        assert_ne!(dependencies(&c).unwrap(), initial);
        c["ready"] = json!(false);
        assert!(dependencies(&c).is_err());
        c["ready"] = json!(true);
        for bad in [
            json!([]),
            json!([{"ticket_id":id,"state":"done"}]),
            json!([{"ticket_id":id,"completion_id":id}]),
            json!([{"ticket_id":id,"completion_id":id,"state":"failed"}]),
            json!([{"ticket_id":"other","completion_id":id}]),
        ] {
            c["dependencies"] = bad;
            assert!(dependencies(&c).is_err());
        }
    }
    #[test]
    fn foreign_session_cannot_claim_current_scope() -> Result<()> {
        let id = "11111111-1111-4111-8111-111111111111";
        let other = "22222222-2222-4222-8222-222222222222";
        let mut input = json!({"device_id":id,"project_id":id,"session_id":id,"ticket_id":id,"execution_id":id,"snapshot_id":id,"row_version":7});
        let status = json!({"codex_device":true,"device_id":id,"session_id":id,"context":{"project_id":id,"access_pending":false,"unified_device":true,"project_scopes":{"read":true,"execution:report":true},"expires_at":"9999-12-31T00:00:00Z"}});
        let current = json!({"codex_device":true,"device_id":id,"session_id":id,"ticket_id":id,"execution_id":id,"snapshot_id":id,"assigned_to_caller":true,"state":"in_progress","row_version":7,"context":{"ready":true,"charter_changed_since_start":false,"ticket":{"project_id":id,"id":id}}});
        let original = Binding::parse(&serde_json::to_vec(&input)?)?;
        assert!(original.status(&status) && original.current(&current));
        input["session_id"] = json!(other);
        let forged = Binding::parse(&serde_json::to_vec(&input)?)?;
        assert!(!forged.status(&status) && !forged.current(&current));
        input["directory"] = json!("selected");
        assert!(Binding::parse(&serde_json::to_vec(&input)?).is_err());
        Ok(())
    }
    #[test]
    fn rejects_injected_or_empty_identity() {
        assert!(!valid("--project"));
        assert!(!valid("00000000-0000-0000-0000-000000000000"));
        assert!(!valid("cccccccc-cccc-cccc-cccc-ccccccccccc "));
        assert!(Binding::parse(&[0; 1025]).is_err());
    }
}
