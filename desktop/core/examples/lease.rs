//! Disposable, in-process authority simulator. No device pairing or real Hub.
use std::time::{SystemTime, UNIX_EPOCH};
use witchup_core::{
    Result,
    coordinator::Ledger,
    delegation::{Capability, Desktop, Grant, Receipt, Request, Target},
    tools::{Registry, Tool, harness::dsh},
};
fn main() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let package = Registry::default().reviewed(Tool::Dsh, true)?;
    let target = Target {
        workspace: [1; 16],
        project: [2; 16],
        device: [3; 16],
        operator: [4; 16],
        ticket: [5; 16],
        execution: [6; 16],
        snapshot: [7; 16],
        revision: 15,
    };
    let mut desktop = Desktop::open(dir.path(), target)?;
    let mut ledger = Ledger::open(dir.path())?;
    let offer = desktop.offer(Capability::DshProposal)?;
    let t = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs() as i64;
    let grant = Grant {
        offer,
        lease: [11; 16],
        epoch: 4,
        issued: t,
        expires: t + 60,
    };
    let local = desktop.accept(grant)?;
    let selected = Request {
        grant,
        request: [12; 16],
        approval: [13; 16],
        worktree: [14; 32],
        baseline: package.hash(),
        input: dsh::fixture_digest(),
    };
    let wire = serde_json::to_vec(&selected)?;
    let request = Request::parse(&wire)?;
    let approval = |r: &Request| r == &selected;
    assert!(dsh::delegated_fixture(&package, &desktop, &mut ledger, &request, |_| false).is_err());
    let report = dsh::delegated_fixture(&package, &desktop, &mut ledger, &request, approval)?
        .ok_or("already processed")?;
    println!("simulated authority, installed DSH, local provider: {report:?}");
    if !report.passed() {
        return Err("contract mismatch".into());
    }
    assert!(dsh::delegated_fixture(&package, &desktop, &mut ledger, &request, approval)?.is_none());
    let mut hub = std::collections::BTreeMap::new();
    let pending = desktop.pending(&ledger, &request)?;
    assert_eq!(pending.len(), 5);
    // Client receives the first message but its ACK never arrives.
    let identity = |r: &Receipt| {
        (
            r.target.execution,
            r.request,
            r.source_lease,
            r.source_epoch,
            r.seq,
        )
    };
    hub.insert(identity(&pending[0]), pending[0].event.clone());
    drop(ledger);
    drop(desktop);
    assert!(!local.valid());
    let mut ledger = Ledger::open(dir.path())?;
    let mut desktop = Desktop::open(dir.path(), target)?;
    assert!(desktop.pending(&ledger, &request).is_err());
    let renewed = Grant {
        offer: desktop.reconcile_offer(&selected)?,
        lease: [22; 16],
        epoch: 5,
        ..grant
    };
    let renewed_permit = desktop.accept(renewed)?;
    assert!(dsh::delegated_fixture(&package, &desktop, &mut ledger, &request, approval).is_err());
    assert!(desktop.acknowledge(&ledger, &request, &pending[0]).is_err());
    let replay = desktop.pending(&ledger, &request)?;
    assert_eq!(replay.len(), pending.len());
    for (a, b) in replay.iter().zip(pending.iter()) {
        assert_eq!(identity(a), identity(b));
        assert_eq!(a.event, b.event);
        assert_eq!(a.epoch, renewed.epoch);
    }
    let pending = replay;
    let mut wrong = pending[0].clone();
    wrong.epoch -= 1;
    assert!(desktop.acknowledge(&ledger, &request, &wrong).is_err());
    assert!(desktop.acknowledge(&ledger, &request, &pending[1]).is_err());
    for r in &pending {
        let frame = serde_json::to_vec(r)?;
        let decoded: Receipt = serde_json::from_slice(&frame)?;
        if let Some(previous) = hub.insert(identity(&decoded), decoded.event.clone()) {
            assert_eq!(previous, decoded.event)
        }
        desktop.acknowledge(&ledger, &request, &decoded)?;
    }
    assert_eq!(hub.len(), 5);
    assert!(desktop.pending(&ledger, &request)?.is_empty());
    desktop.disconnect()?;
    assert!(!renewed_permit.valid());
    assert!(desktop.pending(&ledger, &request).is_err());
    assert!(desktop.accept(grant).is_err());
    println!(
        "fixture: launch=1 unique_events=5 restart=reconciled lost_ack=reconciled stale=denied offline=denied"
    );
    Ok(())
}
