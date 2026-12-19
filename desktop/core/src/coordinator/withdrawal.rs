use super::*;
use crate::delegation::{Accepted, Capability, Desktop, Grant, Permit, Request, Target};
use std::cell::RefCell;

// The SQLite busy callback runs synchronously on the ledger thread. Release
// the second connection only after withdrawal, with no scheduler assumptions.
thread_local! {
    static WRITER: RefCell<Option<(Connection, Permit)>> = const { RefCell::new(None) };
}
fn withdraw_on_contention(_: i32) -> bool {
    let Some((db, permit)) = WRITER.take() else {
        return false;
    };
    permit.invalidate();
    db.execute_batch("ROLLBACK").is_ok()
}

#[test]
fn withdrawal_while_waiting_for_writer_keeps_receipt_pending() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let target = Target {
        workspace: [1; 16],
        project: [2; 16],
        device: [3; 16],
        operator: [4; 16],
        ticket: [5; 16],
        execution: [6; 16],
        snapshot: [7; 16],
        revision: 1,
    };
    let mut ledger = Ledger::open(dir.path())?;
    let mut desktop = Desktop::open(dir.path(), target)?;
    let issued = time::OffsetDateTime::now_utc().unix_timestamp();
    let grant = Grant {
        offer: desktop.offer(Capability::CodexProposal)?,
        lease: [8; 16],
        epoch: 1,
        issued,
        expires: issued + 60,
    };
    let permit = desktop.accept(grant)?;
    let req = Request {
        grant,
        request: [9; 16],
        approval: [10; 16],
        worktree: [11; 32],
        baseline: [12; 32],
        input: [13; 32],
    };
    assert!(matches!(
        desktop.admit(&mut ledger, &req, true, |_| true)?,
        Accepted::New { .. }
    ));
    let ack = desktop.pending(&ledger, &req)?.remove(0);
    let writer = Connection::open(dir.path().join("witchup.db"))?;
    writer.execute_batch("BEGIN IMMEDIATE")?;
    WRITER.set(Some((writer, permit.clone())));
    ledger.0.busy_handler(Some(withdraw_on_contention))?;
    let result = desktop.acknowledge(&ledger, &req, &ack);
    ledger.0.busy_handler(None)?;
    assert!(WRITER.take().is_none());
    assert!(!permit.valid());
    assert!(result.is_err());
    desktop.disconnect()?;
    let fresh = Grant {
        offer: desktop.reconcile_offer(&req)?,
        epoch: 2,
        lease: [14; 16],
        ..grant
    };
    desktop.accept(fresh)?;
    let current = desktop.pending(&ledger, &req)?.remove(0);
    assert_eq!(current.seq, ack.seq);
    assert!(desktop.acknowledge(&ledger, &req, &ack).is_err());
    // Simulate cancellation after the update has executed but before commit.
    let intent = req.intent()?;
    let result = ledger.acknowledge_bound(
        &intent,
        current.seq,
        || Ok(()),
        || !ledger.pending(&intent).unwrap().is_empty(),
    );
    assert!(result.is_err());
    assert_eq!(
        desktop.pending(&ledger, &req)?,
        std::slice::from_ref(&current)
    );
    desktop.acknowledge(&ledger, &req, &current)?;
    assert!(desktop.pending(&ledger, &req)?.is_empty());
    Ok(())
}
