//! Native host only. The transport must authenticate the peer and resolve
//! current read access independently of every field in the client frame.
use crate::{
    coordinator::Ledger,
    delegation::{Desktop, Target},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
mod session;
pub mod summary;
pub mod task;
pub use session::local_session;

/// Never deserialize authorization from the wire. Session identifies the
/// authenticated OS session, not a short-lived CLI process.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct ReadAccess {
    pub session: [u8; 16],
    pub target: Target,
    pub request: [u8; 16],
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Failure {
    Denied,
    Offline,
    Expired,
    Unsupported,
    Unknown,
    Stale,
    Invalid,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Query {
    version: u8,
    request_id: [u8; 16],
    operation_id: [u8; 16],
    expected_revision: i64,
    limit: u8,
    cursor: Option<Cursor>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cursor {
    offset: u8,
    snapshot: [u8; 32],
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Page {
    pub operation_id: [u8; 16],
    pub phase: String,
    pub events: Vec<(String, i64, bool)>,
    pub next: Option<Cursor>,
}

/// Read the original operation without re-admission, renewing a lease,
/// changing a running permit or consuming pending receipts.
pub fn progress(
    desktop: &Desktop,
    ledger: &Ledger,
    bytes: &[u8],
    authorize: impl Fn() -> Result<ReadAccess, Failure>,
) -> Result<Page, Failure> {
    use Failure::*;
    if bytes.len() > 2048 {
        return Err(Invalid);
    }
    crate::unique::check(bytes).map_err(|_| Invalid)?;
    let q: Query = serde_json::from_slice(bytes).map_err(|_| Invalid)?;
    if q.version != 1 {
        return Err(Unsupported);
    }
    if !(1..=16).contains(&q.limit) {
        return Err(Invalid);
    }
    let access = authorize()?;
    if access.session == [0; 16]
        || !access.target.valid()
        || access.request != q.request_id
        || access.target.execution != q.operation_id
    {
        return Err(Denied);
    }
    if q.expected_revision != access.target.revision {
        return Err(Stale);
    }
    let _read = ledger.history_snapshot().map_err(|_| Unknown)?;
    let req = desktop.recovery_request(ledger).map_err(|_| Unknown)?;
    if req.grant.offer.target != access.target || req.request != access.request {
        return Err(Denied);
    }
    let intent = req.intent().map_err(|_| Unknown)?;
    let phase = ledger
        .existing(&intent)
        .map_err(|_| Unknown)?
        .ok_or(Unknown)?;
    if !matches!(
        phase.as_str(),
        "intent"
            | "approved"
            | "started"
            | "result"
            | "proposed"
            | "applying"
            | "applied"
            | "diff"
            | "build"
            | "unit"
            | "tested"
            | "accepted"
            | "committed"
            | "review"
            | "merged"
            | "complete"
            | "cancelled"
            | "unknown"
    ) {
        return Err(Unknown);
    }
    let events = ledger.timeline(intent.execution).map_err(|_| Unknown)?;
    let mut hash = Sha256::new();
    hash.update(b"witchup/progress/v1");
    hash.update(access.session);
    hash.update(intent.digest);
    hash.update(serde_json::to_vec(&(&phase, &events)).map_err(|_| Unknown)?);
    let snapshot = hash.finalize().into();
    let start = match q.cursor {
        None => 0,
        Some(c)
            if c.snapshot == snapshot && c.offset > 0 && usize::from(c.offset) < events.len() =>
        {
            usize::from(c.offset)
        }
        _ => return Err(Stale),
    };
    let end = (start + usize::from(q.limit)).min(events.len());
    let next = (end < events.len()).then_some(Cursor {
        offset: end as u8,
        snapshot,
    });
    if authorize()? != access {
        return Err(Denied);
    }
    Ok(Page {
        operation_id: intent.execution,
        phase,
        events: events[start..end].to_vec(),
        next,
    })
}
