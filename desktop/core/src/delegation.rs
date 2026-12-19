//! Desktop side of the delegated execution protocol. Native host only.
//! The caller authenticates the Hub transport and the local desktop
//! independently. A Client status reply or a ticket version is never a lease.
use crate::{
    Result,
    coordinator::{Admission, Intent, Ledger},
    store::control,
};
use rusqlite::{Connection, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
type Id = [u8; 16];
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Target {
    pub workspace: Id,
    pub project: Id,
    pub device: Id,
    pub operator: Id,
    pub ticket: Id,
    pub execution: Id,
    pub snapshot: Id,
    pub revision: i64,
}
impl Target {
    pub(crate) fn valid(self) -> bool {
        self.revision > 0
            && ![
                self.workspace,
                self.project,
                self.device,
                self.operator,
                self.ticket,
                self.execution,
                self.snapshot,
            ]
            .contains(&[0; 16])
    }
    fn scope(self) -> [u8; 32] {
        let mut h = Sha256::new();
        for v in [self.workspace, self.project, self.device, self.execution] {
            h.update(v)
        }
        h.finalize().into()
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    Snapshot,
    CodexProposal,
    CodexFilterChange,
    CodexNativeCheck,
    DshNativeCheck,
    DshApiCheck,
    AgyNativeCheck,
    CodexText,
    DshApiText,
    AgyText,
    DshProposal,
    Reconcile { original: [u8; 32] },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Offer {
    pub version: u8,
    pub target: Target,
    pub challenge: Id,
    pub capability: Capability,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Grant {
    pub offer: Offer,
    pub lease: Id,
    pub epoch: i64,
    pub issued: i64,
    pub expires: i64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub grant: Grant,
    pub request: Id,
    pub approval: Id,
    pub worktree: [u8; 32],
    pub baseline: [u8; 32],
    pub input: [u8; 32],
}
/// This is the complete event surface. No model data, paths, prompts, process
/// IDs or output can appear in the outbound event. Only an authenticated
/// transport can supply an acknowledgement.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Receipt {
    pub target: Target,
    pub lease: Id,
    pub epoch: i64,
    pub source_epoch: i64,
    pub source_lease: Id,
    pub request: Id,
    pub seq: i64,
    pub event: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commitment: Option<[u8; 32]>,
}
impl Request {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        if bytes.len() > 4096 {
            return Err("oversized request".into());
        }
        crate::unique::check(bytes).map_err(|_| "ambiguous request")?;
        serde_json::from_slice(bytes).map_err(|_| "invalid request".into())
    }
    pub(crate) fn intent(&self) -> Result<Intent> {
        let target = self.grant.offer.target;
        if self.request == [0; 16]
            || self.approval == [0; 16]
            || self.input == [0; 32]
            || self.worktree == [0; 32]
            || self.baseline == [0; 32]
            || !matches!(
                self.grant.offer.capability,
                Capability::CodexProposal
                    | Capability::DshProposal
                    | Capability::CodexFilterChange
                    | Capability::CodexNativeCheck
                    | Capability::DshNativeCheck
                    | Capability::DshApiCheck
                    | Capability::AgyNativeCheck
                    | Capability::CodexText
                    | Capability::DshApiText
                    | Capability::AgyText
            )
        {
            return Err("proposal not authorized".into());
        }
        Ok(Intent {
            device: target.device,
            request: self.request,
            execution: target.execution,
            snapshot: target.snapshot,
            workspace: self.worktree,
            digest: Sha256::digest(serde_json::to_vec(self)?).into(),
            lease: self.grant.epoch,
            expires: self.grant.expires,
        })
    }
}
fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(i64::MAX, |t| t.as_secs() as i64)
}
pub(crate) fn nonce() -> Result<Id> {
    let mut id = windows_sys::core::GUID::default();
    if unsafe { windows_sys::Win32::System::Com::CoCreateGuid(&mut id) } != 0 {
        return Err("challenge unavailable".into());
    }
    let mut b = [0; 16];
    b[..4].copy_from_slice(&id.data1.to_be_bytes());
    b[4..6].copy_from_slice(&id.data2.to_be_bytes());
    b[6..8].copy_from_slice(&id.data3.to_be_bytes());
    b[8..].copy_from_slice(&id.data4);
    Ok(b)
}
/// Only a durable high-water mark survives losing a connection. A fresh
/// challenge prevents a disk restore from resurrecting an old grant.
pub struct Desktop {
    db: Connection,
    _pins: Vec<std::fs::File>,
    target: Target,
    offer: Option<(Offer, Instant)>,
    current: Option<Permit>,
}
#[derive(Clone)]
pub struct Permit {
    grant: Grant,
    alive: Arc<AtomicBool>,
    deadline: Instant,
}
impl Permit {
    /// Validate a fresh poll on the authenticated Client channel. Only the
    /// same request can continue. Status-only replies (including cancel),
    /// errors and changed requests all permanently invalidate this permit.
    pub fn confirm_delivery(&self, selected: &Request, reply: Result<Vec<u8>>) -> bool {
        if self.matches(selected)
            && reply
                .and_then(|b| Request::parse(&b))
                .is_ok_and(|r| r == *selected)
            && self.valid()
        {
            return true;
        }
        self.invalidate();
        false
    }
    /// Stop this generation from the native cancellation listener even
    /// while the coordinator is blocked. The owner calls disconnect to audit
    /// the withdrawal before offering another generation.
    pub fn invalidate(&self) {
        self.alive.store(false, Ordering::Release);
    }
    /// Safe to poll on every read/launch callback without opening SQLite.
    pub fn valid(&self) -> bool {
        let t = now();
        if t < self.grant.issued || t >= self.grant.expires || Instant::now() >= self.deadline {
            self.invalidate()
        }
        self.alive.load(Ordering::Acquire)
    }
    pub fn matches(&self, r: &Request) -> bool {
        self.grant == r.grant && self.valid()
    }
}
pub enum Accepted {
    New {
        permit: Box<Permit>,
        intent: Box<Intent>,
    },
    Existing(String),
    Wait,
}
impl Desktop {
    pub fn open(dir: &Path, target: Target) -> Result<Self> {
        if !target.valid() {
            return Err("unbound desktop".into());
        }
        use std::os::windows::fs::OpenOptionsExt;
        let mut pins = crate::scan::local_directory(dir)?;
        let lock = std::fs::File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .share_mode(0)
            .custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT)
            .open(dir.join(format!("lease-{:x}.lock", Sha256::digest(target.scope()))))?;
        if !lock.metadata()?.is_file() || crate::scan::links(&lock)? != 1 {
            return Err("invalid lock".into());
        }
        pins.push(lock);
        let db = control(dir)?;
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS desktop_epochs(
            scope BLOB PRIMARY KEY NOT NULL,epoch INTEGER NOT NULL,lease BLOB UNIQUE NOT NULL);
            CREATE TABLE IF NOT EXISTS desktop_audit(
            seq INTEGER PRIMARY KEY AUTOINCREMENT,scope BLOB NOT NULL,epoch INTEGER NOT NULL,
            action TEXT NOT NULL,at INTEGER NOT NULL DEFAULT(unixepoch()))",
        )?;
        // A prior process may have lost its audit write. A binding on disk
        // never restores the old permit. Record the gap before accepting work.
        db.busy_timeout(Duration::ZERO)?;
        db.execute(
            "INSERT INTO desktop_audit(scope,epoch,action)
             SELECT scope,epoch,'closed_unconfirmed' FROM desktop_epochs e
             WHERE scope=?1 AND NOT EXISTS (
               SELECT 1 FROM desktop_audit a WHERE a.scope=e.scope AND a.epoch=e.epoch
               AND a.action IN ('withdrawn','closed_unconfirmed'))",
            [target.scope()],
        )?;
        Ok(Self {
            _pins: pins,
            db,
            target,
            offer: None,
            current: None,
        })
    }
    pub fn offer(&mut self, capability: Capability) -> Result<Offer> {
        if self.current.is_some() {
            return Err("withdraw previous generation".into());
        }
        let offer = Offer {
            version: 1,
            target: self.target,
            challenge: nonce()?,
            capability,
        };
        self.offer = Some((offer, Instant::now()));
        Ok(offer)
    }
    /// Only call on the authenticated response channel for this offer.
    /// No grant issuance, account access or transport fallback lives here.
    pub fn accept(&mut self, g: Grant) -> Result<Permit> {
        let (expected, sent) = self.offer.ok_or("no outstanding offer")?;
        let t = now();
        if self.current.is_some()
            || g.offer != expected
            || g.epoch <= 0
            || g.lease == [0; 16]
            || g.issued <= 0
            || g.issued > t
            || g.expires <= t
            || g.expires - g.issued > 120
            || sent.elapsed() > Duration::from_secs(15)
        {
            return Err("unverified lease".into());
        }
        let deadline = sent + Duration::from_secs((g.expires - t) as u64);
        if deadline <= Instant::now() {
            return Err("late grant".into());
        }
        let scope = self.target.scope();
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if tx.execute(
            "INSERT INTO desktop_epochs(scope,epoch,lease) VALUES(?,?,?)
            ON CONFLICT(scope) DO UPDATE SET epoch=excluded.epoch,lease=excluded.lease
            WHERE excluded.epoch>desktop_epochs.epoch AND excluded.lease<>desktop_epochs.lease",
            params![scope, g.epoch, g.lease],
        )? != 1
        {
            return Err("stale epoch".into());
        }
        tx.execute(
            "INSERT INTO desktop_audit(scope,epoch,action) VALUES(?,?,'accepted')",
            params![scope, g.epoch],
        )?;
        tx.commit()?;
        self.offer = None;
        let permit = Permit {
            grant: g,
            alive: Arc::new(AtomicBool::new(true)),
            deadline,
        };
        self.current = Some(permit.clone());
        Ok(permit)
    }
    /// Revoke before any I/O. Offline stop never needs a server round trip.
    pub fn disconnect(&mut self) -> Result<()> {
        self.offer = None;
        if let Some(p) = &self.current {
            p.invalidate();
            // Keep the invalid permit as a barrier until the audit commits.
            // A retry can only withdraw this exact generation.
            self.db.execute(
                "INSERT INTO desktop_audit(scope,epoch,action) VALUES(?,?,'withdrawn')",
                params![self.target.scope(), p.grant.epoch],
            )?;
            self.current = None;
        }
        Ok(())
    }
    pub fn revoke(&mut self, grant: Grant) -> Result<()> {
        if self.current.as_ref().is_none_or(|p| p.grant != grant) {
            return Err("stale revoke".into());
        }
        self.disconnect()
    }
    /// Local authorization and dependencies come from the trusted host,
    /// never from the request body. Only Admission::New may start a job.
    pub fn admit(
        &self,
        ledger: &mut Ledger,
        r: &Request,
        ready: bool,
        approved: impl Fn(&Request) -> bool,
    ) -> Result<Accepted> {
        let p = self.current.as_ref().ok_or("offline")?;
        let intent = r.intent()?;
        let live = || p.matches(r) && approved(r) && p.valid();
        let frame = serde_json::to_vec(r)?;
        let state = ledger.admit_bound(&intent, ready, live, Some(&frame))?;
        Ok(match state {
            Admission::New => Accepted::New {
                permit: Box::new(p.clone()),
                intent: Box::new(intent),
            },
            Admission::Existing(phase) => Accepted::Existing(phase),
            Admission::Wait => Accepted::Wait,
        })
    }
    pub fn snapshot(&self, g: Grant) -> Result<Target> {
        if g.offer.capability != Capability::Snapshot
            || self
                .current
                .as_ref()
                .is_none_or(|p| p.grant != g || !p.valid())
        {
            return Err("snapshot denied".into());
        }
        Ok(self.target)
    }
    /// Recover only the typed metadata committed with the original intent.
    /// This does not restore a permit or authorize any new work.
    pub fn recovery_request(&self, ledger: &Ledger) -> Result<Request> {
        let frame = ledger.desktop_frame(self.target.execution)?;
        let req = Request::parse(&frame)?;
        if req.grant.offer.target != self.target
            || serde_json::to_vec(&req)? != frame
            || ledger.existing(&req.intent()?)?.is_none()
        {
            return Err("unconfirmed recovery record".into());
        }
        Ok(req)
    }
    /// Mint a fresh challenge only for the exact locally confirmed request.
    /// The issuer must independently check the digest and the current target.
    pub fn reconcile_offer(&mut self, req: &Request) -> Result<Offer> {
        if self.target != req.grant.offer.target {
            return Err("target changed".into());
        }
        self.offer(Capability::Reconcile {
            original: req.intent()?.digest,
        })
    }
    pub fn pending(&self, ledger: &Ledger, req: &Request) -> Result<Vec<Receipt>> {
        let intent = req.intent()?;
        let p = self
            .current
            .as_ref()
            .filter(|p| {
                p.valid()
                    && (p.grant == req.grant
                        || (self.target == req.grant.offer.target
                            && p.grant.epoch > req.grant.epoch
                            && p.grant.lease != req.grant.lease
                            && p.grant.offer.capability
                                == Capability::Reconcile {
                                    original: intent.digest,
                                }))
            })
            .ok_or("no current authority")?;
        let mut out = Vec::new();
        for (seq, event) in ledger.pending(&intent)? {
            if !matches!(
                event.as_str(),
                "intent" | "approved" | "launch" | "result" | "exit_ok" | "uncertain" | "stopped"
            ) && !(req.grant.offer.capability == Capability::CodexFilterChange
                && matches!(event.as_str(), "apply_intent" | "verified_change"))
            {
                return Err("unsupported event".into());
            }
            out.push(Receipt {
                target: self.target,
                lease: p.grant.lease,
                epoch: p.grant.epoch,
                source_epoch: req.grant.epoch,
                source_lease: req.grant.lease,
                request: req.request,
                seq,
                commitment: if matches!(event.as_str(), "apply_intent" | "verified_change") {
                    Some(ledger.change_proof(&intent)?)
                } else {
                    None
                },
                event,
            });
        }
        if !p.valid() {
            return Err("late".into());
        }
        Ok(out)
    }
    pub fn acknowledge(&self, ledger: &Ledger, req: &Request, ack: &Receipt) -> Result<()> {
        let permit = self.current.as_ref().ok_or("offline")?;
        ledger.acknowledge_bound(
            &req.intent()?,
            ack.seq,
            || {
                if self.pending(ledger, req)?.first() != Some(ack) {
                    return Err("unexpected acknowledgement".into());
                }
                Ok(())
            },
            || permit.valid(),
        )
    }
}
impl Drop for Desktop {
    fn drop(&mut self) {
        if let Some(p) = self.current.take() {
            p.invalidate()
        }
    }
}
