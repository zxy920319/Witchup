//! Native Agent read-back and bounded progress through the existing Client.
//! No vault dispatch, account switching, claim/start/complete or generic RPC.
pub mod workspace;
use super::{
    package::{Pins, profile},
    process::Run,
};
use crate::Result;
use serde_json::{Value, json};
use std::time::Duration;
// Keep the independent CLI and the exact Skill it ships in one build-time pair.
// Approval of the Desktop RPC transport alone does not grant management access.
pub const CLIENT_SHA256: &str = CLIENT_PINS.0;
pub(super) const CLIENT_PINS: (&str, &str) = match (
    crate::compat_option_env!("WUMODE_INDEPENDENT_CLIENT_SHA256", "WITCHUP_INDEPENDENT_CLIENT_SHA256"),
    crate::compat_option_env!("WUMODE_EMBEDDED_SKILL_SHA256", "WITCHUP_EMBEDDED_SKILL_SHA256"),
) {
    (None, None) => (
        "3bee0bff973ec86a913893c09918433b0b36c3ef551cc7aefcb1a02073633902",
        "f88eae3623f90b4d28b15b25bd5f97ea37ec8856047364b60c51e8b8a656d03c",
    ),
    (Some(cli), Some(skill)) if valid_digest(cli) && valid_digest(skill) => (cli, skill),
    _ => panic!("expected both independent Client and Skill lowercase SHA-256 pins"),
};

const fn valid_digest(value: &str) -> bool {
    let bytes = value.as_bytes();
    let mut i = 0;
    let mut nonzero = false;
    while i < bytes.len() {
        let c = bytes[i];
        if !c.is_ascii_digit() && !(c >= b'a' && c <= b'f') {
            return false;
        }
        nonzero |= c != b'0';
        i += 1;
    }
    bytes.len() == 64 && nonzero
}
pub mod installation;

#[derive(Debug)]
struct Mismatch;
impl std::fmt::Display for Mismatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("execution mismatch")
    }
}
impl std::error::Error for Mismatch {}

#[derive(Debug)]
struct Expired;
impl std::fmt::Display for Expired {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("grant expired")
    }
}
impl std::error::Error for Expired {}

enum Purpose {
    Display,
    Reconcile,
    Report(String),
}
fn deadline(raw: &str, purpose: &Purpose, now: i64) -> Result<Option<i64>> {
    if raw == "9999-12-31T00:00:00Z" {
        return Ok(None);
    }
    let end = time::OffsetDateTime::parse(raw, &time::format_description::well_known::Rfc3339)
        .map_err(|_| "invalid grant expiry")?
        .unix_timestamp();
    if end <= now {
        return Err(Expired.into());
    }
    if !matches!(purpose, Purpose::Display) {
        return Err("limited grant is display-only".into());
    }
    Ok(Some(end))
}

#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Observation {
    Checking,
    Expired,
    Matched,
    Mismatch,
    Unavailable,
}
/// A point-in-time display value only. No operation accepts this as a grant.
pub fn observe(input: &[u8]) -> Observation {
    inspect(input).0
}

/// Only a matched startup check may identify the original pairing in settings.
/// No launch material, session identifier or credentials cross the UI boundary.
#[derive(Clone, serde::Serialize)]
pub struct Pairing {
    origin: String,
    device: String,
    project: String,
    pub memory_read: Option<bool>,
    pub execution_start: Option<bool>,
    pub vault_manage: Option<bool>,
    pub checked_at: u64,
    pub expires_at: Option<i64>,
}
impl Pairing {
    pub fn expired(&self) -> bool {
        self.expires_at
            .is_some_and(|end| time::OffsetDateTime::now_utc().unix_timestamp() >= end)
    }
}
pub fn inspect(input: &[u8]) -> (Observation, Option<Pairing>) {
    let Ok(b) = Binding::parse(input) else {
        return (Observation::Unavailable, None);
    };
    b.inspect()
}
impl Binding {
    pub fn inspect(&self) -> (Observation, Option<Pairing>) {
        match self.exchange(Purpose::Display) {
            Ok(pairing) if pairing.expired() => (Observation::Expired, None),
            Ok(pairing) => (Observation::Matched, Some(pairing)),
            Err(e) if e.is::<Expired>() => (Observation::Expired, None),
            Err(e) if e.is::<Mismatch>() => (Observation::Mismatch, None),
            Err(_) => (Observation::Unavailable, None),
        }
    }
}

#[derive(Clone, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Binding {
    #[serde(skip)]
    identity: std::sync::Arc<std::sync::OnceLock<(String, String)>>,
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
        b.check_exchange(Purpose::Reconcile, None, true, true)
            .map(|_| ())
    };
    match verify() {
        Ok(()) => Observation::Matched,
        Err(e) if e.is::<Mismatch>() => Observation::Mismatch,
        Err(_) => Observation::Unavailable,
    }
}
pub(super) fn valid(s: &str) -> bool {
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
    fn origin(&self, list: &Value) -> Result<String> {
        let mut rows = list
            .as_array()
            .ok_or("missing connections")?
            .iter()
            .filter(|r| r["project_id"] == self.project_id && r["device_id"] == self.device_id);
        let row = rows.next().ok_or("connection unavailable")?;
        if rows.next().is_some()
            || row["managed_by"] != self.device_id
            || row["unified_device"] != true
            || row["use_device_flag"] != true
        {
            return Err(Mismatch.into());
        }
        let raw = row["origin"].as_str().ok_or("missing origin")?;
        let url = url::Url::parse(raw).map_err(|_| "invalid origin")?;
        if url.scheme() != "https" || url.origin().ascii_serialization() != raw {
            return Err("unsupported origin".into());
        }
        if self.identity.get().is_some_and(|(origin, _)| origin != raw) {
            return Err(Mismatch.into());
        }
        Ok(raw.to_owned())
    }
    fn status(&self, v: &Value) -> Result<String> {
        let c = &v["context"];
        if !self.same(v) || c["project_id"] != self.project_id || c["managed_by"] != self.device_id
        {
            return Err(Mismatch.into());
        }
        let grant = c["grant_id"]
            .as_str()
            .filter(|id| valid(id))
            .ok_or("missing grant")?;
        if self.identity.get().is_some_and(|(_, id)| id != grant) {
            return Err(Mismatch.into());
        }
        if c["access_pending"] == false
            && c["unified_device"] == true
            && c["project_scopes"]["read"] == true
            && c["project_scopes"]["execution:report"] == true
            && c["expires_at"].is_string()
        {
            Ok(grant.to_owned())
        } else {
            Err("grant unavailable".into())
        }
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
            // Hub omits this flag after acknowledgement. A freshly copied
            // snapshot alone cannot attest an execution has accepted changes.
            && matches!(v.get("context_changed"), None | Some(Value::Bool(false)))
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
        self.exchange(Purpose::Reconcile).map(drop)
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
        self.exchange(Purpose::Report(key)).map(drop)
    }
    pub fn eligibility(&self) -> Result<usize> {
        self.results().map(|r| r.len())
    }
    pub(super) fn results(&self) -> Result<Dependencies> {
        self.check_exchange(Purpose::Reconcile, None, true, false)
            .map(|(_, r)| r)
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
        self.check_exchange(
            Purpose::Reconcile,
            Some((recipient, id, expected)),
            true,
            false,
        )
        .map(|_| ())
    }
    fn exchange(&self, purpose: Purpose) -> Result<Pairing> {
        self.check_exchange(purpose, None, false, false)
            .map(|(p, _)| p)
    }
    fn check_exchange(
        &self,
        purpose: Purpose,
        handoff: Option<(&str, &str, &Dependencies)>,
        check: bool,
        receiving: bool,
    ) -> Result<(Pairing, Dependencies)> {
        let home = profile()?;
        let image = crate::names::cli_image(&home);
        let mut pins = Pins::default();
        pins.file(&image, CLIENT_SHA256)?;
        let cwd = tempfile::tempdir()?;
        pins.dir(cwd.path())?;
        let mut env = super::process::environment(&home)?;
        env.insert(
            "CODEX_THREAD_ID".into(),
            std::env::var("CODEX_THREAD_ID").map_err(|_| "native session missing")?,
        );
        let run = |args: &[&str], input: &[u8]| -> Result<Value> {
            let result = Run {
                single_process: false,
                image: &image,
                cwd: cwd.path(),
                env: env.clone(),
                args,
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
        let origin = self.origin(&run(&["projects", "--access"], b"")?)?;
        let query = |op: &str, input: &[u8]| {
            run(
                &[
                    "--device",
                    &self.device_id,
                    "--project",
                    &self.project_id,
                    op,
                ],
                input,
            )
        };
        let status = query("status", b"")?;
        let grant = self.status(&status)?;
        let checked_at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_secs();
        let expires_at = deadline(
            status["context"]["expires_at"]
                .as_str()
                .ok_or("missing expiry")?,
            &purpose,
            checked_at.try_into()?,
        )?;
        let current = query(
            "context",
            &serde_json::to_vec(&json!({"ticket_id":self.ticket_id}))?,
        )?;
        if (receiving && !self.received(&current)) || (!receiving && !self.current(&current)) {
            return Err(Mismatch.into());
        }
        if expires_at.is_some_and(|end| time::OffsetDateTime::now_utc().unix_timestamp() >= end) {
            return Err(Expired.into());
        }
        // Concurrent clones must also agree before any progress write.
        let identity = (origin.clone(), grant);
        if self.identity.get_or_init(|| identity.clone()) != &identity {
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
        if let Purpose::Report(key) = purpose {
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
        let c = &status["context"];
        Ok((
            Pairing {
                origin,
                device: self.device_id.clone(),
                project: self.project_id.clone(),
                checked_at,
                expires_at,
                memory_read: c["memory_read"].as_bool(),
                execution_start: c["project_scopes"]["execution:start"].as_bool(),
                vault_manage: c["project_scopes"]["vault:manage"].as_bool(),
            },
            results,
        ))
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
    fn binding_conflict_differs_from_missing_scope_and_never_switches_target() -> Result<()> {
        let b = Binding {
            identity: Default::default(),
            device_id: "d".into(),
            project_id: "p".into(),
            session_id: "s".into(),
            ticket_id: "t".into(),
            execution_id: "e".into(),
            snapshot_id: "snap".into(),
            row_version: 1,
        };
        let status = json!({"codex_device":true,"device_id":"d","session_id":"s","context":{"managed_by":"d","grant_id":"aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa","project_id":"p","access_pending":false,"unified_device":true,"project_scopes":{"read":true,"execution:report":true},"expires_at":"9999-12-31T00:00:00Z"}});
        let row = json!({"device_id":"d","project_id":"p","managed_by":"d","unified_device":true,"use_device_flag":true,"origin":"https://hub.invalid:8443"});
        let clone = b.clone();
        let origin = b.origin(&json!([{"project_id":"other"},row]))?;
        assert_eq!(origin, "https://hub.invalid:8443");
        assert!(b.origin(&json!([row, row])).unwrap_err().is::<Mismatch>());
        for raw in [
            "https://user@hub.invalid",
            "https://hub.invalid/?token=test",
            "http://hub.invalid",
            "https://hub.invalid/path",
        ] {
            let mut other = row.clone();
            other["origin"] = json!(raw);
            assert!(b.origin(&json!([other])).is_err());
        }
        b.identity.set((origin, b.status(&status)?)).unwrap();
        let mut changed = row.clone();
        changed["origin"] = json!("https://other.invalid");
        assert!(
            clone
                .origin(&json!([changed]))
                .unwrap_err()
                .is::<Mismatch>()
        );
        let mut replaced = status.clone();
        replaced["context"]["grant_id"] = json!("bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb");
        assert!(clone.status(&replaced).unwrap_err().is::<Mismatch>());
        let mut current = json!({
            "codex_device":true,"device_id":"d","session_id":"s",
            "ticket_id":"t","execution_id":"e","snapshot_id":"snap",
            "row_version":1,"state":"in_progress","assigned_to_caller":true,
            "context":{"ticket":{"id":"t","project_id":"p"},"ready":true,
                       "charter_changed_since_start":false}
        });
        assert!(b.current(&current));
        for flag in [json!(true), Value::Null, json!("false"), json!(0)] {
            current["context_changed"] = flag;
            assert!(!b.current(&current));
        }
        current["context_changed"] = json!(false);
        assert!(b.current(&current));
        current["context"]["charter_changed_since_start"] = json!(true);
        assert!(!b.current(&current));
        for field in [
            "/device_id",
            "/session_id",
            "/context/project_id",
            "/context/managed_by",
        ] {
            let mut other = status.clone();
            *other.pointer_mut(field).unwrap() = json!("other");
            assert!(b.status(&other).unwrap_err().is::<Mismatch>());
        }
        for field in [
            "/context/project_scopes/read",
            "/context/project_scopes/execution:report",
            "/context/unified_device",
            "/context/expires_at",
            "/context/access_pending",
        ] {
            let mut other = status.clone();
            *other.pointer_mut(field).unwrap() = Value::Null;
            assert!(!b.status(&other).unwrap_err().is::<Mismatch>());
        }
        b.status(&status)?;
        Ok(())
    }
    #[test]
    fn finite_grants_are_display_only_and_expire_at_the_boundary() -> Result<()> {
        let raw = "1970-01-01T01:01:00+01:00";
        assert_eq!(deadline(raw, &Purpose::Display, 59)?, Some(60));
        for now in [60, 61] {
            assert!(
                deadline(raw, &Purpose::Display, now)
                    .unwrap_err()
                    .is::<Expired>()
            );
        }
        for purpose in [Purpose::Reconcile, Purpose::Report(String::new())] {
            assert!(deadline(raw, &purpose, 59).is_err());
            assert_eq!(deadline("9999-12-31T00:00:00Z", &purpose, 59)?, None);
        }
        assert!(deadline("2030-01-01T00:00:00", &Purpose::Display, 59).is_err());
        Ok(())
    }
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
        let status = json!({"codex_device":true,"device_id":id,"session_id":id,"context":{"project_id":id,"managed_by":id,"grant_id":id,"access_pending":false,"unified_device":true,"project_scopes":{"read":true,"execution:report":true},"expires_at":"9999-12-31T00:00:00Z"}});
        let current = json!({"codex_device":true,"device_id":id,"session_id":id,"ticket_id":id,"execution_id":id,"snapshot_id":id,"assigned_to_caller":true,"state":"in_progress","row_version":7,"context":{"ready":true,"charter_changed_since_start":false,"ticket":{"project_id":id,"id":id}}});
        let original = Binding::parse(&serde_json::to_vec(&input)?)?;
        assert!(original.status(&status).is_ok() && original.current(&current));
        input["session_id"] = json!(other);
        let forged = Binding::parse(&serde_json::to_vec(&input)?)?;
        assert!(forged.status(&status).is_err() && !forged.current(&current));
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

pub fn assistant_boards() -> Result<Vec<String>> {
    let home = profile()?;
    let image = crate::names::cli_image(&home);
    let mut pins = Pins::default();
    pins.file(&image, CLIENT_SHA256)?;
    let cwd = tempfile::tempdir()?;
    pins.dir(cwd.path())?;
    let mut env = super::process::environment(&home)?;
    // CLI discovery requires a profile namespace. Never borrow an agent session.
    env.insert("CODEX_THREAD_ID".into(), crate::model_settings::assistant::id()?);
    let run = |args: &[&str], input: &[u8]| -> Result<Value> {
        let result = Run {
            single_process: false,
            image: &image,
            cwd: cwd.path(),
            env: env.clone(),
            args,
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

    let rows = run(&["projects", "--access"], b"")?;
    let mut boards = std::collections::BTreeMap::new();
    for row in rows.as_array().ok_or("connections")? {
        let (Some(raw), Some(id)) = (row["origin"].as_str(), row["project_id"].as_str()) else {
            continue;
        };
        if row["unified_device"] != true
            || !url::Url::parse(raw)
                .is_ok_and(|u| u.scheme() == "https" && u.origin().ascii_serialization() == raw)
            || id.len() != 36
            || !id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
        {
            continue;
        }
        boards
            .entry(raw)
            .or_insert_with(|| format!("{raw}/app/#board?project={id}"));
    }
    Ok(boards.into_values().collect())
}

#[test]
#[ignore = "requires an approved local unified Client profile"]
fn discover_local_workspace() -> Result<()> {
    assert!(!assistant_boards()?.is_empty(), "no workspace discovered");
    Ok(())
}
