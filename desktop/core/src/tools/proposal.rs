//! Native Desktop connector. The WebView never selects an executable, profile,
//! request, tool input or transport endpoint.
pub mod completion;
pub(crate) mod evidence;
pub use super::process::dsh_env::{LocalInput, desktop_startup};
use super::{
    Registry, Tool,
    harness::{codex, dsh, native},
    package::{Pins, profile},
    process::{Run, environment},
};
use crate::{
    Result,
    coordinator::Ledger,
    delegation::{Capability, Desktop, Grant, Receipt, Request, Target},
};
pub use evidence::evidence_project;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    cell::Cell,
    path::Path,
    thread::sleep,
    time::{Duration, Instant},
};

#[derive(Deserialize, Serialize, Clone, Copy)]
#[serde(deny_unknown_fields)]
struct Plan {
    target: Target,
    capability: Capability,
    request: [u8; 16],
    approval: [u8; 16],
    worktree: [u8; 32],
    baseline: [u8; 32],
    input: [u8; 32],
}
// A route fixes both the executable and the exact reviewed input. In
// particular the two native DSH credential paths cannot share approvals.
fn route(capability: Capability, text: Option<&str>) -> Result<(Tool, [u8; 32])> {
    if let Some(tool) = text_tool(capability) {
        return Ok((
            tool,
            native::Task::new(tool, text.ok_or("missing task")?)?.digest()?,
        ));
    }
    if text.is_some() {
        return Err("unexpected input".into());
    }
    Ok(match capability {
        Capability::DshProposal => (Tool::Dsh, dsh::fixture_digest()),
        Capability::AgyNativeCheck => (Tool::Agy, native::input(Tool::Agy)?),
        Capability::CodexNativeCheck => (Tool::Codex, native::input(Tool::Codex)?),
        Capability::DshApiCheck => (Tool::Dsh, native::commitment(Tool::Dsh, true)?),
        Capability::DshNativeCheck => (Tool::Dsh, native::input(Tool::Dsh)?),
        Capability::CodexFilterChange => (Tool::Codex, codex::input()),
        _ => return Err("unsupported capability".into()),
    })
}
fn text_tool(cap: Capability) -> Option<Tool> {
    match cap {
        Capability::CodexText => Some(Tool::Codex),
        Capability::AgyText => Some(Tool::Agy),
        Capability::DshApiText => Some(Tool::Dsh),
        _ => None,
    }
}
/// Reopen only an approved desktop result for this OS user. No new grant,
/// model invocation or network access. The caller supplies no file path.
#[derive(Serialize)]
pub struct Saved {
    pub cursor: [u8; 16],
    pub older: bool,
    pub request: String,
    pub project: String,
    pub ticket: String,
    pub tool: String,
    pub pending: bool,
    pub answer: String,
}
pub fn latest(dir: &Path, before: Option<[u8; 16]>) -> Result<Option<Saved>> {
    let db = Ledger::open(dir)?;
    let Some(id) = db.latest_text(before)? else {
        return Ok(None);
    };
    Ok(Some(read_saved(&db, id)?))
}
pub fn selected(dir: &Path, id: [u8; 16]) -> Result<Saved> {
    read_saved(&Ledger::open(dir)?, id)
}
fn read_saved(db: &Ledger, id: [u8; 16]) -> Result<Saved> {
    let bytes = db.desktop_frame(id)?;
    let req: Request = canonical(&bytes)?;
    let k = req.intent()?;
    let cap = req.grant.offer.capability;
    if k.execution != id {
        return Err("changed execution".into());
    }
    let tool = text_tool(cap).ok_or("invalid text capability")?;
    let target = req.grant.offer.target;
    Ok(Saved {
        cursor: id,
        older: db.latest_text(Some(id))?.is_some(),
        request: uuid(k.request),
        project: uuid(target.project),
        ticket: uuid(target.ticket),
        tool: tool.name().to_owned(),
        pending: !db.pending(&k)?.is_empty(),
        answer: db.full_text(&k)?,
    })
}

#[derive(Serialize)]
pub struct TaskRow {
    completion: completion::Choice,
    cursor: [u8; 16],
    project: String,
    ticket: String,
    request: String,
    tool: &'static str,
    phase: String,
    checkout: Option<&'static str>,
    change: bool,
    checks: Option<crate::coordinator::Checks>,
    started: i64,
    pending: usize,
    events: Vec<(String, i64, bool)>,
    text: bool,
}
// The list reads metadata only. Opening a result separately rechecks the
// execution binding, exit proof and sealed payload in full_text.
pub fn recent(dir: &Path) -> Result<Vec<TaskRow>> {
    let db = Ledger::open(dir)?;
    let choices = completion::db(dir)?;
    let _snapshot = db.history_snapshot()?;
    db.recent_desktop()?
        .into_iter()
        .map(|(cursor, started)| {
            let req: Request = canonical(&db.desktop_frame(cursor)?)?;
            let k = req.intent()?;
            if cursor != k.execution {
                return Err("changed execution".into());
            }
            let phase = db.existing(&k)?.ok_or("missing turn")?;
            let target = req.grant.offer.target;
            let cap = req.grant.offer.capability;
            let tool = match cap {
                Capability::CodexFilterChange
                | Capability::CodexNativeCheck
                | Capability::CodexProposal
                | Capability::CodexText => Tool::Codex,
                Capability::DshNativeCheck
                | Capability::DshApiCheck
                | Capability::DshProposal
                | Capability::DshApiText => Tool::Dsh,
                Capability::AgyNativeCheck | Capability::AgyText => Tool::Agy,
                _ => return Err("unexpected capability".into()),
            };
            let events = db.timeline(cursor)?;
            if events.is_empty()
                || events.len() == 32
                || events.iter().any(|e| {
                    !matches!(
                        e.0.as_str(),
                        "intent"
                            | "approved"
                            | "launch"
                            | "result"
                            | "exit_ok"
                            | "apply_intent"
                            | "verified_change"
                            | "diff"
                            | "build"
                            | "unit"
                            | "integration"
                            | "acceptance"
                            | "commit"
                            | "pr"
                            | "merged"
                            | "hub_confirmed"
                            | "stopped"
                            | "uncertain"
                    )
                })
            {
                return Err("unrecognized receipts".into());
            }
            let change = cap == Capability::CodexFilterChange;
            let checks = if change { db.checks(&k).ok() } else { None };
            Ok(TaskRow {
                completion: completion::choice(&choices, &req)?,
                change,
                checks,
                cursor,
                checkout: db.checkout_state(cursor)?,
                project: uuid(target.project),
                ticket: uuid(target.ticket),
                request: uuid(k.request),
                tool: tool.name(),
                started,
                pending: events.iter().filter(|e| !e.2).count(),
                events,
                text: text_tool(cap).is_some() && phase == "proposed",
                phase,
            })
        })
        .collect()
}
fn split(bytes: &[u8]) -> Result<(&[u8], Option<&str>)> {
    if bytes.len() > 6144 {
        return Err("oversized input".into());
    }
    match bytes
        .iter()
        .position(|&b| b == b'\n')
        .map(|i| (&bytes[..i], &bytes[i + 1..]))
    {
        Some((frame, task)) => Ok((frame, Some(std::str::from_utf8(task)?))),
        None => Ok((bytes, None)),
    }
}
impl Plan {
    fn request(self, grant: Grant) -> Request {
        Request {
            grant,
            request: self.request,
            approval: self.approval,
            worktree: self.worktree,
            baseline: self.baseline,
            input: self.input,
        }
    }
    fn parse(bytes: &[u8]) -> Result<Self> {
        let (frame, text) = split(bytes)?;
        let p: Self = canonical(frame)?;
        let (_, expected) = route(p.capability, text)?;
        if !p.target.valid()
            || p.request == [0; 16]
            || p.approval == [0; 16]
            || p.worktree == [0; 32]
            || p.baseline == [0; 32]
            || p.input != expected
        {
            return Err("unsupported proposal".into());
        }
        Ok(p)
    }
}
fn canonical<T: DeserializeOwned + Serialize>(bytes: &[u8]) -> Result<T> {
    if bytes.len() > 4096 {
        return Err("oversized frame".into());
    }
    let parsed: T = serde_json::from_slice(bytes).map_err(|_| "invalid frame")?;
    if serde_json::to_vec(&parsed)? != bytes {
        return Err("ambiguous frame".into());
    }
    Ok(parsed)
}
pub(crate) fn uuid(id: [u8; 16]) -> String {
    let h = format!("{:032x}", u128::from_be_bytes(id));
    format!(
        "{}-{}-{}-{}-{}",
        &h[..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..]
    )
}
mod batch;
pub use batch::{BatchTask, pool};
/// One native handoff. The renderer can only confirm the current request.
#[derive(Clone, Serialize)]
pub struct Schedule {
    pub project: String,
    pub execution: String,
    pub ticket: String,
    pub request: String,
    pub origin: Option<String>,
    pub paired_locally: bool,
    pub device: String,
    pub tool: &'static str,
    #[serde(skip)]
    target: Target,
    #[serde(skip)]
    bytes: std::sync::Arc<[u8]>,
}
impl Schedule {
    pub fn parse(input: &[u8]) -> Result<Self> {
        if input.len() > 6401 {
            return Err("oversized schedule".into());
        }
        let n = input
            .iter()
            .position(|&b| b == b'\n')
            .ok_or("missing origin")?;
        let source = std::str::from_utf8(&input[..n])?;
        let origin = if source == "-" {
            None
        } else {
            let host = source.strip_prefix("https://").ok_or("invalid origin")?;
            if host.is_empty()
                || n > 256
                || !host
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b".-:".contains(&c))
            {
                return Err("invalid host".into());
            }
            Some(source.to_owned())
        };
        let bytes = &input[n + 1..];
        let plan = Plan::parse(bytes)?;
        let target = plan.target;
        if !target.valid() {
            return Err("missing target".into());
        }
        let tool = match plan.capability {
            Capability::CodexFilterChange
            | Capability::CodexNativeCheck
            | Capability::CodexText => "Codex",
            Capability::DshNativeCheck | Capability::DshProposal => "DSH",
            Capability::AgyNativeCheck | Capability::AgyText => "AGY",
            _ => return Err("separate local opt-in required".into()),
        };
        Ok(Self {
            project: uuid(target.project),
            execution: uuid(target.execution),
            ticket: uuid(target.ticket),
            request: uuid(plan.request),
            origin,
            paired_locally: false,
            device: uuid(target.device),
            tool,
            target,
            bytes: bytes.into(),
        })
    }
    pub fn pair(
        &self,
        restore: bool,
        confirm: impl FnOnce() -> bool,
        live: impl Fn() -> bool,
    ) -> Result<Option<String>> {
        if self.ready() || !live() || !confirm() || !live() {
            return Ok(None);
        }
        let op = if restore { "check-binding" } else { "init" };
        let origin = self.origin.as_deref().ok_or("existing binding only")?;
        let client = Client::open(self.target)?;
        let digest: [u8; 32] = canonical(&client.invoke(
            &["desktop", op, &self.project, &self.execution, origin],
            b"",
            &live,
        )?)?;
        if !live() {
            return Err("recheck pairing".into());
        }
        Ok(Some(digest.iter().map(|b| format!("{b:02x}")).collect()))
    }
    fn disconnect_frame(bytes: &[u8]) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec(&Plan::parse(bytes)?)?)
    }
    pub fn disconnect(&self, live: impl Fn() -> bool) -> Result<()> {
        self.binding_exchange("disconnect", live)
    }
    pub fn probe(&self, live: impl Fn() -> bool) -> Result<()> {
        self.binding_exchange("probe", live)
    }
    fn binding_exchange(&self, op: &str, live: impl Fn() -> bool) -> Result<()> {
        let origin = self.origin.as_deref().ok_or("missing origin")?;
        if !self.paired_locally || !live() {
            return Err("unavailable binding".into());
        }
        let frame = Self::disconnect_frame(&self.bytes)?;
        let ack = Client::open(self.target)?.invoke(
            &["desktop", op, &self.project, &self.execution, origin],
            &frame,
            live,
        )?;
        if ack != b"true" {
            return Err("unconfirmed binding response".into());
        }
        Ok(())
    }
    pub fn ready(&self) -> bool {
        self.origin.is_none() || self.paired_locally
    }
    pub fn into_plan(self) -> Result<std::sync::Arc<[u8]>> {
        if !self.ready() {
            return Err("not initialized".into());
        }
        Ok(self.bytes)
    }
}
struct Client {
    target: Target,
    _pins: Pins,
    cwd: tempfile::TempDir,
    image: std::path::PathBuf,
}
#[derive(Debug)]
struct InvalidClientSignature;

impl std::fmt::Display for InvalidClientSignature {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Client signature validation failed")
    }
}
impl std::error::Error for InvalidClientSignature {}

fn pinned_client(pins: &mut Pins) -> Result<std::path::PathBuf> {
    let (image, digest) = if cfg!(debug_assertions)
        || (cfg!(feature = "local-rc") && crate::compat_option_env!("WUMODE_DESKTOP_RPC_V1_SHA256", "WITCHUP_DESKTOP_RPC_V1_SHA256").is_none())
    {
        (
            crate::names::client_image(std::env::current_exe()?.parent().ok_or("client")?),
            crate::compat_option_env!("WUMODE_CLIENT_SHA256", "WITCHUP_CLIENT_SHA256"),
        )
    } else {
        (
            crate::names::cli_image(&profile()?),
            crate::compat_option_env!("WUMODE_DESKTOP_RPC_V1_SHA256", "WITCHUP_DESKTOP_RPC_V1_SHA256"),
        )
    };
    let file = pins.file(&image, digest.ok_or("missing client protocol pin")?)?;
    if !cfg!(debug_assertions) && crate::compat_option_env!("WUMODE_DESKTOP_RPC_V1_SHA256", "WITCHUP_DESKTOP_RPC_V1_SHA256").is_some() {
        super::package::signed(&image, &file).map_err(|_| InvalidClientSignature)?;
    }
    Ok(image)
}

pub fn check_client() -> Result<()> {
    pinned_client(&mut Pins::default()).map(|_| ())
}

/// Read-only packaging probe. Never select the staged file for execution.
#[cfg(feature = "local-rc")]
pub fn check_staged_rpc() -> Result<()> {
    let digest = crate::compat_option_env!("WUMODE_DESKTOP_RPC_V1_SHA256", "WITCHUP_DESKTOP_RPC_V1_SHA256")
        .ok_or("missing client protocol pin")?;
    if digest != super::bridge::CLIENT_SHA256 {
        return Err("discovery and RPC client differ".into());
    }
    let image = std::env::current_exe()?.with_file_name("wumode-client.exe");
    let mut pins = Pins::default();
    let file = pins.file(&image, digest)?;
    super::package::signed(&image, &file)
}
fn receiver_failure(error: &(dyn std::error::Error + 'static)) -> &'static str {
    if error.is::<InvalidClientSignature>() {
        "CLIENT_SIGNATURE_INVALID"
    } else if error.is::<super::package::DigestMismatch>() {
        "CLIENT_HASH_MISMATCH"
    } else if error.downcast_ref::<std::io::Error>().is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound) {
        "CLIENT_NOT_FOUND"
    } else {
        "CLIENT_CHECK_FAILED"
    }
}

pub fn task_client_status() -> &'static str {
    if !cfg!(debug_assertions) && crate::compat_option_env!("WUMODE_DESKTOP_RPC_V1_SHA256", "WITCHUP_DESKTOP_RPC_V1_SHA256").is_none() {
        return "RPC_PIN_MISSING";
    }
    match check_client() {
        Ok(()) => "verified",
        Err(error) => receiver_failure(error.as_ref()),
    }
}

#[test]
fn distinguishes_receiver_failures() {
    use std::io::{Error, ErrorKind};
    assert_eq!(receiver_failure(&InvalidClientSignature), "CLIENT_SIGNATURE_INVALID");
    assert_eq!(receiver_failure(&Error::from(ErrorKind::NotFound)), "CLIENT_NOT_FOUND");
    assert_eq!(receiver_failure(&Error::from(ErrorKind::PermissionDenied)), "CLIENT_CHECK_FAILED");
}

impl Client {
    fn open(target: Target) -> Result<Self> {
        let mut pins = Pins::default();
        let image = pinned_client(&mut pins)?;
        let cwd = tempfile::tempdir()?;
        pins.dir(cwd.path())?;
        Ok(Self {
            target,
            _pins: pins,
            cwd,
            image,
        })
    }
    fn exchange(
        &self,
        op: &str,
        data: &impl Serialize,
        live: impl Fn() -> bool,
    ) -> Result<Vec<u8>> {
        self.invoke(
            &[
                "desktop",
                op,
                &uuid(self.target.project),
                &uuid(self.target.execution),
            ],
            &serde_json::to_vec(data)?,
            live,
        )
    }
    fn invoke(&self, args: &[&str], input: &[u8], live: impl Fn() -> bool) -> Result<Vec<u8>> {
        let mut env = environment(&profile()?)?;
        env.insert("APPDATA".into(), std::env::var("APPDATA")?);
        let result = Run {
            single_process: true,
            image: &self.image,
            env,
            args,
            input,
            cwd: self.cwd.path(),
            timeout: Duration::from_secs(5),
        }
        .execute(|_| Ok(()), live)?;
        if result.code != 0 || result.diagnostics != 0 || result.stdout.len() > 4096 {
            return Err("unavailable client".into());
        }
        // The Go HTTP encoder terminates its single JSON frame with LF.
        // Strip at most one delimiter. Keep canonical payload validation.
        let mut frame = result.stdout;
        if frame.last() == Some(&b'\n') {
            frame.pop();
        }
        Ok(frame)
    }
    fn flush(&self, desk: &Desktop, ledger: &Ledger, req: &Request) -> Result<()> {
        for event in desk.pending(ledger, req)? {
            let ack: Receipt = canonical(&self.exchange("receipt", &event, || true)?)?;
            desk.acknowledge(ledger, req, &ack)?;
        }
        Ok(())
    }
    // Never retry on a lost response. A receipt ACK or a matching poll is
    // not a consumed model slot for this process.
    fn reserve_model(&self, r: &Request, live: impl Fn() -> bool) -> Result<()> {
        #[derive(Serialize, Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Reservation {
            reserved: Request,
        }
        let reply: Reservation = canonical(&self.exchange("model-once", r, &live)?)?;
        if reply.reserved != *r || !live() {
            return Err("unconfirmed model slot".into());
        }
        Ok(())
    }
    fn withdraw(&self, desk: &mut Desktop, g: Grant) -> Result<Status> {
        desk.disconnect()?;
        let s: Status = canonical(&self.exchange("withdraw", &g, || true)?)?;
        if s.available || s.epoch != g.epoch {
            return Err("unconfirmed withdrawal".into());
        }
        Ok(s)
    }
    fn reserve_change(
        &self,
        r: &Request,
        commitment: [u8; 32],
        live: impl Fn() -> bool,
    ) -> Result<()> {
        #[derive(Serialize, Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Change {
            change: Selection,
        }
        #[derive(Serialize, Deserialize, PartialEq)]
        #[serde(deny_unknown_fields)]
        struct Selection {
            request: Request,
            commitment: [u8; 32],
        }
        let reviewed = Selection {
            request: *r,
            commitment,
        };
        let reply: Change = canonical(&self.exchange("apply-once", &reviewed, &live)?)?;
        if reply.change != reviewed || !live() {
            return Err("unconfirmed change approval".into());
        }
        Ok(())
    }
}
#[derive(Deserialize, Serialize)]
struct Status {
    phase: String,
    epoch: i64,
    sequence: i64,
    available: bool,
    cancel_requested: bool,
}
#[derive(Serialize, Clone, Copy, Debug, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Checking,
    Waiting,
    Review,
    Starting,
    Running,
    Stopping,
    Reconciling,
    Declined,
    Withdrawn,
    StoppedPending,
    Stopped,
    Proposed,
    ChangeReview,
    Applying,
    Applied,
    Unknown,
}
impl Phase {
    pub fn finished(self) -> bool {
        matches!(
            self,
            Self::Declined
                | Self::Withdrawn
                | Self::StoppedPending
                | Self::Stopped
                | Self::Proposed
                | Self::Applied
                | Self::Unknown
        )
    }
}
/// A local approval is bound to the exact delivered action and reviewed package.
/// The UI can return a proof but never receives the live permit.
#[derive(Clone, Serialize)]
pub struct Preview {
    device: String,
    epoch: String,
    expires: i64,
    version: &'static str,
    proof: String,
    #[serde(skip)]
    permit: crate::delegation::Permit,
}
impl Preview {
    fn new(
        req: &Request,
        permit: &crate::delegation::Permit,
        tool: Tool,
        package: [u8; 32],
        prompt: Option<&str>,
    ) -> Result<Self> {
        use sha2::{Digest, Sha256};
        if !permit.matches(req)
            || package == [0; 32]
            || route(req.grant.offer.capability, prompt)? != (tool, req.input)
        {
            return Err("unavailable approval".into());
        }
        let version = super::harness::pinned_version(tool)?;
        let proof = Sha256::new()
            .chain_update(b"desktop-review-v1")
            .chain_update(req.intent()?.digest)
            .chain_update(package)
            .chain_update(tool.name())
            .chain_update(version)
            .finalize();
        Ok(Self {
            device: uuid(req.grant.offer.target.device),
            epoch: req.grant.epoch.to_string(),
            expires: req.grant.expires,
            version,
            proof: format!("{proof:x}"),
            permit: permit.clone(),
        })
    }
    pub fn accepts(&self, proof: &str) -> bool {
        self.proof == proof && self.live()
    }
    pub fn live(&self) -> bool {
        self.permit.valid()
    }
    /// Retire the last displayed proof without renewing or replacing the lease.
    pub fn refresh_display(&mut self) -> Result<()> {
        use sha2::{Digest, Sha256};
        self.proof = format!(
            "{:x}",
            Sha256::new()
                .chain_update(b"desktop-review-refresh")
                .chain_update(&self.proof)
                .chain_update(crate::delegation::nonce()?)
                .finalize()
        );
        Ok(())
    }
    pub fn for_change(&mut self) {
        use sha2::{Digest, Sha256};
        self.proof = format!(
            "{:x}",
            Sha256::new()
                .chain_update(b"apply-filter-change")
                .chain_update(&self.proof)
                .finalize()
        );
    }
}
pub struct Review {
    pub project: String,
    pub ticket: String,
    pub execution: String,
    pub request: String,
    pub revision: i64,
    pub capability: Capability,
    pub preview: Preview,
    pub prompt: Option<String>,
}
pub trait Controls {
    fn display(&self, state: Phase);
    fn review(&self, review: Review);
    fn answer(&self, execution: &str, request: &str, linked: bool, value: String);
    fn change_approved(&self) -> bool;
    fn approved(&self) -> bool;
    fn cancelled(&self) -> bool;
}
fn release_confirmed(ledger: &Ledger, req: &Request, status: &Status) -> Result<()> {
    if status.phase != "verified_change"
        || status.available
        || status.cancel_requested
        || status.sequence <= 0
        || status.epoch < req.grant.epoch
    {
        return Err("unconfirmed change withdrawal".into());
    }
    ledger.release_checkout(req, status.sequence)
}
fn reconcile(client: &Client, desk: &mut Desktop, ledger: &Ledger, r: &Request) -> Result<Phase> {
    let offer = desk.reconcile_offer(r)?;
    let g: Grant = canonical(&client.exchange("offer", &offer, || true)?)?;
    desk.accept(g)?;
    let result = client.flush(desk, ledger, r);
    let status = client.withdraw(desk, g)?;
    result?;
    if ledger.checkout_state(r.intent()?.execution)? == Some("reserved") {
        release_confirmed(ledger, r, &status)?;
    }
    ledger.outcome(r)
}
/// Recover a known operation only. No fallback to run_checked, package
/// selection, model reservation, approval or process launch is permitted.
pub fn recover_operation(dir: &Path, original: &[u8]) -> Result<Phase> {
    let plan = Plan::parse(original)?;
    let mut desktop = Desktop::open(dir, plan.target)?;
    let ledger = Ledger::open(dir)?;
    let request = desktop.recovery_request(&ledger)?;
    if request != plan.request(request.grant) || request.grant.offer.capability != plan.capability {
        return Err("unconfirmed recovery".into());
    }
    let client = Client::open(plan.target)?;
    reconcile(&client, &mut desktop, &ledger, &request)
}

/// Explicit stop reconciliation cannot admit a request, even if the ledger
/// disappeared or the user supplied a different plan after restart.
pub fn sync_stop(dir: &Path, bytes: &[u8]) -> Result<Phase> {
    let plan = Plan::parse(bytes)?;
    let mut desk = Desktop::open(dir, plan.target)?;
    let ledger = Ledger::open(dir)?;
    let r = desk.recovery_request(&ledger)?;
    if r != plan.request(r.grant)
        || r.grant.offer.capability != plan.capability
        || ledger.outcome(&r)? != Phase::Stopped
    {
        return Err("unconfirmed stop".into());
    }
    let client = Client::open(plan.target)?;
    // The original withdrawal may already have committed. Only a higher
    // generation bound to the exact original digest can authorize the ACK.
    let _ = client.withdraw(&mut desk, r.grant);
    reconcile(&client, &mut desk, &ledger, &r)
}
impl Ledger {
    fn outcome(&self, r: &Request) -> Result<Phase> {
        Ok(match self.existing(&r.intent()?)?.as_deref() {
            Some("cancelled") => Phase::Stopped,
            Some("proposed") => Phase::Proposed,
            Some("applied") => Phase::Applied,
            _ => Phase::Unknown,
        })
    }
}
/// The native launcher supplies exactly one operator-selected plan over stdin.
/// Only the Hub may deliver it and the visible window must consent separately.
pub fn run(dir: &Path, bytes: &[u8], ui: &impl Controls, key: Option<LocalInput>) -> Result<Phase> {
    run_checked(dir, bytes, ui, key, || Ok(()))
}
fn run_checked(
    dir: &Path,
    bytes: &[u8],
    ui: &impl Controls,
    key: Option<LocalInput>,
    check: impl Fn() -> Result<()>,
) -> Result<Phase> {
    let plan = Plan::parse(bytes)?;
    let api = matches!(
        plan.capability,
        Capability::DshApiCheck | Capability::DshApiText
    );
    let prompt = split(bytes)?.1;
    let task = text_tool(plan.capability)
        .map(|t| native::Task::new(t, prompt.unwrap_or_default()))
        .transpose()?;
    if api != key.is_some() {
        return Err("local API opt-in required".into());
    }
    let mut desk = Desktop::open(dir, plan.target)?;
    let mut ledger = Ledger::open(dir)?;
    let client = Client::open(plan.target)?;
    if ledger.has_execution(plan.target.execution)? {
        let r = desk.recovery_request(&ledger)?;
        if r != plan.request(r.grant) || r.grant.offer.capability != plan.capability {
            return Err("recovery mismatch".into());
        }
        ui.display(Phase::Reconciling);
        return reconcile(&client, &mut desk, &ledger, &r);
    }
    let change = plan.capability == Capability::CodexFilterChange;
    let trusted = task.is_some()
        || matches!(
            plan.capability,
            Capability::CodexNativeCheck
                | Capability::DshNativeCheck
                | Capability::DshApiCheck
                | Capability::AgyNativeCheck
        );
    let package = Registry::default().reviewed(route(plan.capability, prompt)?.0, true)?;
    // Keep the approved identity independently of the handle reacquired
    // after exit. The ledger also checks its durable approval proof.
    use sha2::{Digest, Sha256};
    let (baseline, selected) = if change {
        let tree = codex::Tree::open(false)?;
        (
            tree.baseline.fingerprint(),
            Some((
                tree.bound(plan.worktree),
                <[u8; 32]>::from(Sha256::digest(&tree.change)),
            )),
        )
    } else {
        (package.hash(), None)
    };
    if baseline != plan.baseline || ui.cancelled() {
        return Err("unconfirmed baseline".into());
    }
    let offer = desk.offer(plan.capability)?;
    let g: Grant = canonical(&client.exchange("offer", &offer, || !ui.cancelled())?)?;
    let permit = desk.accept(g)?;
    let req = plan.request(g);
    let work = (|| -> Result<Phase> {
        ui.display(Phase::Waiting);
        loop {
            if ui.cancelled() {
                return Ok(Phase::Withdrawn);
            }
            if !permit.valid() {
                return Err("expired".into());
            }
            let b = client.exchange("poll", &g, || !ui.cancelled())?;
            if let Ok(status) = canonical::<Status>(&b) {
                if status.epoch != g.epoch
                    || !status.available
                    || status.cancel_requested
                    || status.phase != "offered"
                {
                    return Err("unavailable".into());
                }
                sleep(Duration::from_millis(250));
                continue;
            }
            if !permit.confirm_delivery(&req, Ok(b)) {
                return Err("wrong delivery".into());
            }
            break;
        }
        ui.review(Review {
            project: uuid(plan.target.project),
            ticket: uuid(plan.target.ticket),
            execution: uuid(plan.target.execution),
            request: uuid(plan.request),
            revision: plan.target.revision,
            capability: plan.capability,
            preview: Preview::new(&req, &permit, package.tool(), package.hash(), prompt)?,
            prompt: prompt.map(str::to_owned),
        });
        let poll =
            || permit.confirm_delivery(&req, client.exchange("poll", &g, || !ui.cancelled()));
        let mut when = Instant::now();
        while !ui.approved() {
            if ui.cancelled() {
                return Ok(Phase::Declined);
            }
            if !permit.valid() {
                return Err("expired".into());
            }
            if when.elapsed() >= Duration::from_secs(1) {
                if !poll() {
                    return Err("withdrawn".into());
                }
                when = Instant::now()
            }
            sleep(Duration::from_millis(40));
        }
        check()?;
        if ui.cancelled() || !poll() {
            return Err("no confirmation".into());
        }
        ui.display(Phase::Starting);
        let last = Cell::new(Instant::now());
        let approved = |r: &Request| {
            if r != &req || ui.cancelled() || !permit.valid() {
                return false;
            }
            if last.get().elapsed() >= Duration::from_millis(150) {
                if !poll() {
                    return false;
                }
                last.set(Instant::now());
            }
            !ui.cancelled()
        };
        let running = |l: &Ledger| {
            client.flush(&desk, l, &req)?;
            client.reserve_model(&req, || permit.valid() && !ui.cancelled())?;
            ui.display(Phase::Running);
            Ok(())
        };
        let returned = if trusted {
            use crate::delegation::Accepted;
            let Accepted::New {
                permit: local,
                intent,
            } = desk.admit(&mut ledger, &req, true, approved)?
            else {
                return Err("not a new native request".into());
            };
            let live = || local.matches(&req) && local.valid() && approved(&req);
            native::execute(
                &package,
                &intent,
                key,
                task.as_ref(),
                &mut ledger,
                live,
                running,
            )?
        } else if change {
            codex::supervised(&package, &desk, &mut ledger, &req, approved, running)?
        } else {
            dsh::supervised(&package, &desk, &mut ledger, &req, approved, running)?.is_some()
        };
        ui.display(Phase::Reconciling);
        if !returned
            && ledger.outcome(&req)? != Phase::Stopped
            && !(trusted && ledger.existing(&req.intent()?)?.as_deref() == Some("unknown"))
        {
            return Err("not a new turn".into());
        }
        if permit.valid() {
            client.flush(&desk, &ledger, &req)?;
        } else if returned {
            return Err("result requires reconciliation".into());
        }
        if trusted && returned && !ui.cancelled() && permit.valid() {
            if task.is_some() {
                ui.answer(
                    &uuid(plan.target.execution),
                    &uuid(plan.request),
                    true,
                    ledger.full_text(&req.intent()?)?,
                );
            } else {
                let (linked, value) = ledger
                    .answer(&req.intent()?)?
                    .ok_or("missing typed answer")?;
                ui.answer(
                    &uuid(plan.target.execution),
                    &uuid(plan.request),
                    linked,
                    value.to_string(),
                );
            }
        }
        if change && returned && ledger.outcome(&req)? == Phase::Proposed {
            ui.display(Phase::ChangeReview);
            while !ui.change_approved() {
                if !approved(&req) {
                    return Ok(Phase::Proposed);
                }
                sleep(Duration::from_millis(40));
            }
            if !poll() || !approved(&req) {
                return Ok(Phase::Proposed);
            }
            ui.display(Phase::Applying);
            let mut tree = codex::Tree::open(true)?;
            if tree.baseline.fingerprint() != req.baseline {
                return Err("stale tree".into());
            }
            let live = || permit.matches(&req) && !ui.cancelled() && ui.change_approved();

            let intent = req.intent()?;
            let baseline = tree.bound(req.worktree);
            let (before, after) = selected.ok_or("no reviewed baseline")?;
            if baseline != before || <[u8; 32]>::from(Sha256::digest(&tree.change)) != after {
                return Err("changed review".into());
            }
            client.reserve_change(&req, before.commitment(after)?, live)?;
            ledger.prepare_change(&intent, before, baseline, after, live)?;
            client.flush(&desk, &ledger, &req)?;
            if !poll() || !live() {
                return Err("withdrawn before write".into());
            }
            ledger.register_checkout(&req, tree.baseline, after, live)?;
            let location = (tree.checkout.clone(), tree.main.clone());
            let digest = tree.write(live)?;
            ledger.record(&intent, crate::coordinator::Event::Applied, digest, live)?;
            drop(tree);
            // Optional locator failure must never suppress the verified-change receipt.
            let _ = crate::review::CheckoutRemoval::register(
                dir,
                plan.target.execution,
                &location.0,
                &location.1,
                &uuid(plan.target.ticket),
            );
            client.flush(&desk, &ledger, &req)?;
        }
        ledger.outcome(&req)
    })();
    if matches!(work, Ok(Phase::Declined))
        && !ui.approved()
        && !ledger.has_execution(plan.target.execution)?
    {
        desk.disconnect()?;
        let status: Status = canonical(&client.exchange("decline", &g, || true)?)?;
        if status.phase != "declined"
            || status.available
            || status.sequence != 0
            || status.epoch != g.epoch
            || status.cancel_requested
        {
            return Err("unconfirmed decline".into());
        }
        return Ok(Phase::Declined);
    }
    let withdrawal = client.withdraw(&mut desk, g);
    if matches!(ledger.outcome(&req), Ok(Phase::Stopped)) {
        if withdrawal.is_err() || work.is_err() {
            return Ok(Phase::StoppedPending);
        }
        if !ledger.pending(&req.intent()?)?.is_empty() {
            return Ok(
                reconcile(&client, &mut desk, &ledger, &req).unwrap_or(Phase::StoppedPending)
            );
        }
    }
    let status = withdrawal?;
    if change && work.is_ok() && ledger.existing(&req.intent()?)?.as_deref() == Some("applied") {
        release_confirmed(&ledger, &req, &status)?;
    }
    work
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> Plan {
        Plan {
            target: Target {
                workspace: [1; 16],
                project: [2; 16],
                device: [3; 16],
                operator: [4; 16],
                ticket: [5; 16],
                execution: [6; 16],
                snapshot: [7; 16],
                revision: 8,
            },
            capability: Capability::DshProposal,
            request: [9; 16],
            approval: [10; 16],
            worktree: [11; 32],
            baseline: [12; 32],
            input: dsh::fixture_digest(),
        }
    }
    #[test]
    fn preview_is_scoped_to_delivery_package_and_live_lease() -> Result<()> {
        let d = tempfile::tempdir()?;
        let p = sample();
        let mut desk = Desktop::open(d.path(), p.target)?;
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_secs() as i64;
        let grant = Grant {
            offer: desk.offer(p.capability)?,
            epoch: 1,
            lease: [22; 16],
            issued: t,
            expires: t + 60,
        };
        let permit = desk.accept(grant)?;
        let req = p.request(grant);
        let preview = Preview::new(&req, &permit, Tool::Dsh, [1; 32], None)?;
        assert!(preview.accepts(&preview.proof));
        assert!(Preview::new(&req, &permit, Tool::Codex, [1; 32], None).is_err());
        let mut other = req;
        other.grant.offer.target.device = [9; 16];
        assert!(Preview::new(&other, &permit, Tool::Dsh, [1; 32], None).is_err());
        other = req;
        other.input = [99; 32];
        assert!(Preview::new(&other, &permit, Tool::Dsh, [1; 32], None).is_err());
        assert!(!Preview::new(&req, &permit, Tool::Dsh, [2; 32], None)?.accepts(&preview.proof));
        let mut write = preview.clone();
        write.for_change();
        assert!(!write.accepts(&preview.proof));
        for mut display in [preview.clone(), write.clone()] {
            let old = display.proof.clone();
            display.refresh_display()?;
            assert!(!display.accepts(&old));
            assert!(display.accepts(&display.proof));
            assert_eq!(display.expires, preview.expires);
            assert_eq!(display.epoch, preview.epoch);
        }
        desk.revoke(grant)?;
        assert!(!preview.accepts(&preview.proof));
        assert!(!write.accepts(&write.proof));
        Ok(())
    }
    #[test]
    fn native_previews_reject_other_profiles_and_revoked_permits() -> Result<()> {
        let mut proofs = std::collections::BTreeSet::new();
        for (capability, tool, version) in [
            (Capability::CodexNativeCheck, Tool::Codex, "0.175.0"),
            (Capability::DshNativeCheck, Tool::Dsh, "0.3.0-rc.5"),
            (Capability::DshApiCheck, Tool::Dsh, "0.3.0-rc.5"),
            (Capability::AgyNativeCheck, Tool::Agy, "1.5.26"),
        ] {
            let d = tempfile::tempdir()?;
            let mut plan = sample();
            plan.capability = capability;
            plan.input = route(capability, None)?.1;
            let mut desk = Desktop::open(d.path(), plan.target)?;
            let issued = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_secs() as i64;
            let grant = Grant {
                offer: desk.offer(capability)?,
                epoch: 1,
                lease: [22; 16],
                issued,
                expires: issued + 60,
            };
            let permit = desk.accept(grant)?;
            let mut req = plan.request(grant);
            let preview = Preview::new(&req, &permit, tool, [2; 32], None)?;
            assert_eq!(preview.version, version);
            assert!(proofs.insert(preview.proof.clone()));
            assert!(preview.accepts(&preview.proof));
            assert!(Preview::new(&req, &permit, Tool::Gemini, [2; 32], None).is_err());
            req.input = if capability == Capability::DshApiCheck {
                native::input(Tool::Dsh)?
            } else {
                native::dsh_api_input()?
            };
            assert!(Preview::new(&req, &permit, tool, [2; 32], None).is_err());
            desk.revoke(grant)?;
            assert!(!preview.accepts(&preview.proof));
        }
        Ok(())
    }

    #[test]
    fn text_preview_binds_exact_prompt_and_tool() -> Result<()> {
        let text = "first line\nsecond";
        for capability in [
            Capability::CodexText,
            Capability::AgyText,
            Capability::DshApiText,
        ] {
            let d = tempfile::tempdir()?;
            let mut p = sample();
            p.capability = capability;
            let (tool, input) = route(capability, Some(text))?;
            p.input = input;
            let mut desk = Desktop::open(d.path(), p.target)?;
            let issued = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_secs() as i64;
            let g = Grant {
                offer: desk.offer(capability)?,
                epoch: 1,
                lease: [22; 16],
                issued,
                expires: issued + 60,
            };
            let permit = desk.accept(g)?;
            let req = p.request(g);
            let preview = Preview::new(&req, &permit, tool, [2; 32], Some(text))?;
            assert!(preview.accepts(&preview.proof));
            assert!(
                Preview::new(&req, &permit, tool, [2; 32], Some("first line\nsecond!")).is_err()
            );
            assert!(Preview::new(&req, &permit, tool, [2; 32], None).is_err());
            assert!(Preview::new(&req, &permit, Tool::Claude, [2; 32], Some(text)).is_err());
            desk.revoke(g)?;
            assert!(!preview.accepts(&preview.proof));
        }
        Ok(())
    }
    #[test]
    #[ignore = "requires a pinned Client beside the test executable and a disposable APPDATA"]
    fn isolated_pair_setup() -> Result<()> {
        let dir = std::env::var_os("APPDATA").ok_or("missing profile")?;
        let root = Path::new(&dir);
        if !root
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .starts_with("witchup-pair-test-")
            || root.read_dir()?.next().is_some()
        {
            return Err("empty fixture required".into());
        }
        let input = format!(
            "https://example.invalid\n{}",
            serde_json::to_string(&sample())?
        );
        let plan = Schedule::parse(input.as_bytes())?;
        assert!(plan.pair(false, || false, || true)?.is_none());
        let active = std::cell::Cell::new(true);
        assert!(
            plan.pair(
                false,
                || {
                    active.set(false);
                    true
                },
                || active.get()
            )?
            .is_none()
        );
        assert!(root.read_dir()?.next().is_none());
        let fingerprint = plan.pair(false, || true, || true)?.unwrap();
        assert_eq!(fingerprint.len(), 64);
        assert!(plan.pair(false, || true, || true).is_err());
        assert_eq!(plan.pair(true, || true, || true)?.unwrap(), fingerprint);
        let mut wrong = plan.clone();
        wrong.origin = Some("https://other.invalid".into());
        assert!(wrong.pair(true, || true, || true).is_err());
        assert_eq!(plan.pair(true, || true, || true)?.unwrap(), fingerprint);
        assert!(!serde_json::to_string(&plan)?.contains(&fingerprint));
        Ok(())
    }
    #[test]
    fn reconnect_rejects_changed_project_device_capability_and_prior_lease() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let target = sample().target;
        let mut desk = Desktop::open(dir.path(), target)?;
        let offer = desk.offer(Capability::Snapshot)?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_secs() as i64;
        let grant = Grant {
            offer,
            epoch: 1,
            lease: [22; 16],
            issued: now,
            expires: now + 60,
        };
        let permit = desk.accept(grant)?;
        assert!(permit.valid());
        desk.disconnect()?;
        assert!(!permit.valid());
        let next = desk.offer(Capability::Snapshot)?;
        let renewal = Grant {
            offer: next,
            epoch: 2,
            lease: [23; 16],
            ..grant
        };
        assert!(desk.accept(grant).is_err());
        let mut wrong = renewal;
        wrong.offer.target.device = [42; 16];
        assert!(desk.accept(wrong).is_err());
        wrong = renewal;
        wrong.offer.target.project = [42; 16];
        assert!(desk.accept(wrong).is_err());
        wrong = renewal;
        wrong.offer.capability = Capability::CodexText;
        assert!(desk.accept(wrong).is_err());
        let current = desk.accept(renewal)?;
        assert!(current.valid() && !permit.valid());
        assert_eq!(desk.snapshot(renewal)?, target);
        Ok(())
    }
    #[test]
    fn schedule_is_native_bounded_and_excludes_api() -> Result<()> {
        let mut p = sample();
        p.capability = Capability::DshProposal;
        p.input = dsh::fixture_digest();
        let data = serde_json::to_string(&p)?;
        let init = Schedule::parse(format!("https://example.invalid\n{data}").as_bytes())?;
        assert!(!init.ready());
        assert!(init.into_plan().is_err());
        let attached = Schedule::parse(format!("-\n{data}").as_bytes())?;
        assert_eq!(&*attached.into_plan()?, data.as_bytes());
        for origin in [
            "https://user@host",
            "http://host",
            "https://host/path",
            "https://host?key",
        ] {
            assert!(Schedule::parse(format!("{origin}\n{data}").as_bytes()).is_err())
        }
        p.capability = Capability::DshApiCheck;
        p.input = native::commitment(Tool::Dsh, true)?;
        assert!(Schedule::parse(format!("-\n{}", serde_json::to_string(&p)?).as_bytes()).is_err());
        Ok(())
    }
    #[test]
    fn checkout_registration_and_confirmed_release() -> Result<()> {
        use crate::{
            coordinator::{Baseline, Event},
            delegation::Offer,
        };
        let checkout = tempfile::tempdir()?;
        let nested = checkout.path().join("nested");
        std::fs::create_dir(&nested)?;
        let parents = crate::scan::local_directory(&nested)?;
        let base = Baseline {
            workspace: crate::review::checkout_identity(&crate::scan::open(
                checkout.path(),
                true,
            )?)?,
            branch: [22; 32],
            remote: [23; 32],
            head: [24; 32],
            file: [25; 32],
            contents: [26; 32],
        };
        let dir = tempfile::tempdir()?;
        let mut ledger = Ledger::open(dir.path())?;
        let db = crate::store::control(dir.path())?;
        let after = [27; 32];
        let mut requests = vec![];
        for id in [31, 32] {
            let mut p = sample();
            p.target.execution = [id; 16];
            p.request = [id; 16];
            p.worktree = [id; 32];
            p.capability = Capability::CodexFilterChange;
            p.baseline = base.fingerprint();
            let req = p.request(Grant {
                offer: Offer {
                    version: 1,
                    target: p.target,
                    challenge: [8; 16],
                    capability: p.capability,
                },
                lease: [9; 16],
                epoch: 1,
                issued: 1,
                expires: i64::MAX,
            });
            let k = req.intent()?;
            ledger.admit_bound(&k, true, || true, Some(&serde_json::to_vec(&req)?))?;
            let bound = Baseline {
                workspace: req.worktree,
                ..base
            };
            ledger.record(&k, Event::Approved, bound.fingerprint(), || true)?;
            db.execute(
                "UPDATE turns SET phase='started' WHERE execution=?",
                [k.execution],
            )?;
            ledger.record(&k, Event::Result, after, || true)?;
            ledger.record(&k, Event::Exited, [1; 32], || true)?;
            ledger.prepare_change(&k, bound, bound, after, || true)?;
            assert!(
                ledger
                    .register_checkout(&req, base, after, || true)
                    .is_err()
            );
            for (seq, _) in ledger.pending(&k)? {
                ledger.acknowledge(&k, seq)?
            }
            assert!(
                ledger
                    .register_checkout(&req, base, after, || false)
                    .is_err()
            );
            assert!(
                ledger
                    .register_checkout(
                        &req,
                        Baseline {
                            workspace: [1; 32],
                            ..base
                        },
                        after,
                        || true
                    )
                    .is_err()
            );
            assert_eq!(
                ledger.register_checkout(&req, base, after, || true).is_ok(),
                id == 31
            );
            requests.push(req);
        }
        let req = &requests[0];
        let k = req.intent()?;
        drop(ledger);
        let mut ledger = Ledger::open(dir.path())?;
        assert_eq!(ledger.checkout_state(k.execution)?, Some("reserved"));
        assert!(Ledger::require_idle(dir.path(), &parents).is_err());
        ledger.record(&k, Event::Applied, after, || true)?;
        let seq = ledger.pending(&k)?[0].0;
        let mut status = Status {
            phase: "verified_change".into(),
            epoch: 1,
            available: false,
            cancel_requested: false,
            sequence: seq,
        };
        assert!(release_confirmed(&ledger, req, &status).is_err());
        ledger.acknowledge(&k, seq)?;
        status.sequence += 1;
        assert!(release_confirmed(&ledger, req, &status).is_err());
        status.sequence = seq;
        status.available = true;
        assert!(release_confirmed(&ledger, req, &status).is_err());
        status.available = false;
        release_confirmed(&ledger, req, &status)?;
        assert_eq!(ledger.checkout_state(k.execution)?, Some("released"));
        Ledger::require_idle(dir.path(), &parents)?;
        assert!(release_confirmed(&ledger, req, &status).is_err());
        ledger.register_checkout(&requests[1], base, after, || true)?;
        Ok(())
    }
    #[test]
    fn batch_binds_recipient_and_refuses_duplicate_work() -> Result<()> {
        let mut p = sample();
        p.capability = Capability::CodexText;
        p.input = native::Task::new(Tool::Codex, "fixture")?.digest()?;
        let plan = format!("{}\nfixture", serde_json::to_string(&p)?);
        let one = serde_json::json!({"plan":plan,"session":([12u8;16]),"recipient":([13u8;16]),"handoff":([14u8;16])});
        let bytes = |x: Vec<serde_json::Value>| serde_json::to_vec(&x).unwrap();
        let tasks = BatchTask::parse(&bytes(vec![one.clone()]))?;
        assert!(tasks[0].transfer(tempfile::tempdir()?.path()).is_err());
        assert!(BatchTask::parse(&bytes(vec![one.clone(), one.clone()])).is_err());
        p.request = [20; 16];
        p.approval = [21; 16];
        p.target.ticket = [22; 16];
        p.target.execution = [23; 16];
        p.worktree = [24; 32];
        let mut second = one.clone();
        second["plan"] = format!("{}\nfixture", serde_json::to_string(&p)?).into();
        assert!(BatchTask::parse(&bytes(vec![one.clone(), second.clone()])).is_err());
        second["handoff"] = serde_json::json!(([25u8; 16]));
        assert_eq!(
            BatchTask::parse(&bytes(vec![one.clone(), second]))?.len(),
            2
        );
        let mut self_transfer = one.clone();
        self_transfer["recipient"] = one["session"].clone();
        assert!(BatchTask::parse(&bytes(vec![self_transfer])).is_err());
        Ok(())
    }
    #[test]
    fn text_requires_exact_input_and_profile() -> Result<()> {
        let mut p = sample();
        p.capability = Capability::CodexText;
        p.input = native::Task::new(Tool::Codex, "line\nsecond")?.digest()?;
        let mut buf = serde_json::to_vec(&p)?;
        assert!(Plan::parse(&buf).is_err());
        buf.extend_from_slice(b"\nline\nsecond");
        assert_eq!(Schedule::disconnect_frame(&buf)?, serde_json::to_vec(&p)?);
        buf.push(b'!');
        assert!(Schedule::disconnect_frame(&buf).is_err());
        assert!(Plan::parse(&buf).is_err());
        p.capability = Capability::DshApiText;
        let mut buf = serde_json::to_vec(&p)?;
        buf.extend_from_slice(b"\nline\nsecond");
        assert!(Plan::parse(&buf).is_err());
        Ok(())
    }
    #[test]
    fn api_check_is_not_the_account_route() -> Result<()> {
        let mut p = sample();
        p.capability = Capability::DshApiCheck;
        p.input = native::input(Tool::Dsh)?;
        assert!(Plan::parse(&serde_json::to_vec(&p)?).is_err());
        p.input = native::commitment(Tool::Dsh, true)?;
        Plan::parse(&serde_json::to_vec(&p)?)?;
        for capability in [
            Capability::DshNativeCheck,
            Capability::DshProposal,
            Capability::AgyNativeCheck,
            Capability::CodexNativeCheck,
        ] {
            p.capability = capability;
            assert!(Plan::parse(&serde_json::to_vec(&p)?).is_err());
        }
        Ok(())
    }
    #[test]
    fn filter_change_never_inherits_a_proposal_grant() -> Result<()> {
        let mut p = sample();
        p.capability = Capability::CodexFilterChange;
        assert!(Plan::parse(&serde_json::to_vec(&p)?).is_err());
        p.input = codex::input();
        Plan::parse(&serde_json::to_vec(&p)?)?;
        for capability in [
            Capability::DshProposal,
            Capability::CodexProposal,
            Capability::Snapshot,
        ] {
            p.capability = capability;
            assert!(Plan::parse(&serde_json::to_vec(&p)?).is_err());
        }
        Ok(())
    }
    #[test]
    fn plan_does_not_accept_substituted_input_or_commands() -> Result<()> {
        let p = sample();
        let data = serde_json::to_vec(&p)?;
        assert!(Plan::parse(&data).is_ok());
        for bad in [
            Plan {
                input: [0; 32],
                ..p
            },
            Plan {
                approval: [0; 16],
                ..p
            },
            Plan {
                capability: Capability::CodexProposal,
                ..p
            },
        ] {
            assert!(Plan::parse(&serde_json::to_vec(&bad)?).is_err());
        }
        for capability in [
            Capability::Snapshot,
            Capability::Reconcile { original: [1; 32] },
            Capability::CodexProposal,
        ] {
            let bad = Plan { capability, ..p };
            assert!(
                matches!(Plan::parse(&serde_json::to_vec(&bad)?),Err(e) if e.to_string()=="unsupported capability")
            );
        }
        let mut changed = p;
        changed.target.device = [0; 16];
        assert!(Plan::parse(&serde_json::to_vec(&changed)?).is_err());
        let mut v = serde_json::to_value(p)?;
        v["command"] = true.into();
        assert!(Plan::parse(&serde_json::to_vec(&v)?).is_err());
        assert!(Plan::parse(&[0; 4097]).is_err());
        Ok(())
    }
    #[test]
    fn sync_never_creates_work_for_missing_or_unstopped_turns() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let p = sample();
        let data = serde_json::to_vec(&p)?;
        assert!(sync_stop(dir.path(), &data).is_err());
        let mut ledger = Ledger::open(dir.path())?;
        assert!(!ledger.has_execution(p.target.execution)?);
        let mut d = Desktop::open(dir.path(), p.target)?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_secs() as i64;
        let grant = Grant {
            offer: d.offer(p.capability)?,
            lease: [10; 16],
            epoch: 1,
            issued: now,
            expires: now + 60,
        };
        d.accept(grant)?;
        let req = p.request(grant);
        d.admit(&mut ledger, &req, true, |_| true)?;
        drop(d);
        assert!(sync_stop(dir.path(), &data).is_err());
        let rows = recent(dir.path())?;
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].phase, "intent");
        assert_eq!(rows[0].pending, 1);
        assert_eq!(rows[0].events[0].0, "intent");
        assert!(!rows[0].text);
        assert!(selected(dir.path(), rows[0].cursor).is_err());
        assert!(selected(dir.path(), [0; 16]).is_err());
        assert_eq!(ledger.pending(&req.intent()?)?, vec![(1, "intent".into())]);
        Ok(())
    }
}
