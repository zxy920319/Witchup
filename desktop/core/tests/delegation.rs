//! Transport-independent, synthetic authority and real desktop database.
use std::time::{SystemTime, UNIX_EPOCH};
use wumode_core::{
    Result,
    coordinator::{Event, Ledger},
    delegation::*,
};
#[test]
fn client_reconnect_reads_only_the_authorized_snapshot() -> Result<()> {
    use serde_json::json;
    use wumode_core::client::{Failure::*, ReadAccess, progress};
    let dir = tempfile::tempdir()?;
    let mut db = Ledger::open(dir.path())?;
    let mut host = Desktop::open(dir.path(), target())?;
    let grant = issue(host.offer(Capability::CodexProposal)?, 1);
    host.accept(grant)?;
    let r = request(grant);
    let Accepted::New { permit, intent } = host.admit(&mut db, &r, true, |v| v == &r)? else {
        panic!()
    };
    let access = ReadAccess {
        session: [44; 16],
        target: target(),
        request: r.request,
    };
    let q = json!({"version":1,"requestId":r.request,"operationId":intent.execution,"expectedRevision":15,"limit":1});
    {
        let reader = Ledger::open(dir.path())?;
        let first = progress(&host, &reader, &serde_json::to_vec(&q)?, || Ok(access)).unwrap();
        assert_eq!(first.phase, "intent");
        assert!(first.next.is_none());
    }
    db.record(&intent, Event::Approved, [71; 32], || permit.matches(&r))?;
    let reader = Ledger::open(dir.path())?;
    let read = |body: &serde_json::Value, a| {
        progress(&host, &reader, &serde_json::to_vec(body).unwrap(), || Ok(a))
    };
    assert_eq!(read(&q, access).unwrap().phase, "approved");
    let pending = db.pending(&intent)?;
    let mut more = q.clone();
    more["cursor"] = json!(read(&q, access).unwrap().next.unwrap());
    assert_eq!(read(&more, access).unwrap().events[0].0, "approved");
    assert_eq!(
        read(
            &more,
            ReadAccess {
                session: [45; 16],
                ..access
            }
        )
        .unwrap_err(),
        Stale
    );
    for changed in [
        Target {
            project: [44; 16],
            ..target()
        },
        Target {
            device: [44; 16],
            ..target()
        },
        Target {
            operator: [44; 16],
            ..target()
        },
    ] {
        assert_eq!(
            read(
                &q,
                ReadAccess {
                    target: changed,
                    ..access
                }
            )
            .unwrap_err(),
            Denied
        );
    }
    assert_eq!(
        read(
            &q,
            ReadAccess {
                session: [0; 16],
                ..access
            }
        )
        .unwrap_err(),
        Denied
    );
    let checks = std::cell::Cell::new(0);
    let bytes = serde_json::to_vec(&q)?;
    assert_eq!(
        progress(&host, &db, &bytes, || {
            checks.set(checks.get() + 1);
            if checks.get() == 1 {
                Ok(access)
            } else {
                Err(Expired)
            }
        })
        .unwrap_err(),
        Expired
    );
    assert_eq!(
        progress(&host, &db, &bytes, || Err(Offline)).unwrap_err(),
        Offline
    );
    for (field, value, error) in [
        ("version", json!(2), Unsupported),
        ("operationId", json!(vec![8; 16]), Denied),
        ("requestId", json!(vec![7; 16]), Denied),
        ("expectedRevision", json!(14), Stale),
        ("approved", json!(true), Invalid),
        ("limit", json!(0), Invalid),
    ] {
        let mut bad = q.clone();
        bad[field] = value;
        assert_eq!(read(&bad, access).unwrap_err(), error);
    }
    assert_eq!(pending, db.pending(&intent)?);
    db.acknowledge(&intent, pending[0].0)?;
    assert_eq!(read(&more, access).unwrap_err(), Stale);
    assert!(read(&q, access).unwrap().events[0].2);
    assert!(permit.matches(&r));
    assert!(
        matches!(host.admit(&mut db,&r,true,|v|v==&r)?,Accepted::Existing(phase) if phase=="approved")
    );
    Ok(())
}
// Re-enter this test as a short-lived peer. The child has only the fixture
// identifiers, never the ledger path or a serialized grant.
#[test]
fn short_lived_peer() -> Result<()> {
    use serde_json::json;
    use std::io::{self, Write};
    let Ok(expect) = wumode_core::names::env_var("WUMODE_FIXTURE_EXPECT_PHASE", "WITCHUP_FIXTURE_EXPECT_PHASE") else {
        return Ok(());
    };
    let t = target();
    let query = json!({"version":1,"operationId":t.execution,"requestId":vec![9;16],"expectedRevision":t.revision,"limit":8});
    writeln!(io::stdout(), "\nQUERY {query}")?;
    io::stdout().flush()?;
    let reply: serde_json::Value = serde_json::from_reader(io::stdin())?;
    if expect == "denied" {
        assert_eq!(reply, json!({"error":"denied"}));
    } else {
        assert_eq!(reply["operationId"], query["operationId"]);
        assert_eq!(reply["phase"], expect);
        assert_eq!(reply.as_object().unwrap().len(), 4);
        assert_eq!(
            reply["events"].as_array().unwrap().len(),
            if expect == "intent" { 1 } else { 2 }
        );
    }
    Ok(())
}

#[test]
fn client_exit_does_not_end_the_operation() -> Result<()> {
    use std::{
        io::{BufRead, BufReader, Write},
        process::{Command, Stdio},
    };
    use wumode_core::client::{Failure, ReadAccess, local_session, progress};
    let dir = tempfile::tempdir()?;
    let mut db = Ledger::open(dir.path())?;
    let host_reader = Ledger::open(dir.path())?;
    let mut host = Desktop::open(dir.path(), target())?;
    let grant = issue(host.offer(Capability::CodexProposal)?, 1);
    host.accept(grant)?;
    let r = request(grant);
    let Accepted::New { permit, intent } = host.admit(&mut db, &r, true, |v| v == &r)? else {
        panic!()
    };
    let invoke = |expect: &str, authorized: bool| -> Result<()> {
        let mut peer = Command::new(std::env::current_exe()?)
            .args(["--exact", "short_lived_peer", "--nocapture"])
            .env("WUMODE_FIXTURE_EXPECT_PHASE", expect)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let mut reader = BufReader::new(peer.stdout.take().unwrap());
        let mut line = String::new();
        loop {
            line.clear();
            if reader.read_line(&mut line)? == 0 {
                peer.wait()?;
                return Err("missing query".into());
            }
            if line.starts_with("QUERY ") {
                break;
            }
        }
        let result = progress(&host, &host_reader, &line.as_bytes()[6..], || {
            let session = local_session(&peer)?;
            if !authorized {
                return Err(Failure::Denied);
            }
            Ok(ReadAccess {
                session,
                target: target(),
                request: r.request,
            })
        });
        let reply = match result {
            Ok(page) => serde_json::to_value(page)?,
            Err(error) => serde_json::json!({"error":error}),
        };
        let mut input = peer.stdin.take().unwrap();
        input.write_all(&serde_json::to_vec(&reply)?)?;
        drop(input);
        std::io::copy(&mut reader, &mut std::io::sink())?;
        assert!(peer.wait()?.success());
        assert_eq!(local_session(&peer), Err(Failure::Offline));
        Ok(())
    };
    invoke("intent", true)?;
    assert!(permit.matches(&r));
    db.record(&intent, Event::Approved, [71; 32], || permit.matches(&r))?;
    let pending = db.pending(&intent)?;
    invoke("approved", true)?;
    invoke("denied", false)?;
    assert_eq!(pending, db.pending(&intent)?);
    assert!(permit.matches(&r));
    Ok(())
}

fn target() -> Target {
    Target {
        workspace: [1; 16],
        project: [2; 16],
        device: [3; 16],
        operator: [4; 16],
        ticket: [5; 16],
        execution: [6; 16],
        snapshot: [7; 16],
        revision: 15,
    }
}
fn issue(offer: Offer, epoch: u8) -> Grant {
    let t = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    Grant {
        offer,
        lease: [epoch; 16],
        epoch: epoch as i64,
        issued: t,
        expires: t + 60,
    }
}
fn request(grant: Grant) -> Request {
    Request {
        grant,
        request: [9; 16],
        approval: [10; 16],
        worktree: [11; 32],
        baseline: [12; 32],
        input: [13; 32],
    }
}
#[test]
fn locked_databases_never_delay_invalidation_or_lose_the_withdrawal() -> Result<()> {
    let d = tempfile::tempdir()?;
    let dir = d.path();
    let mut desktop = Desktop::open(dir, target())?;
    let grant = issue(desktop.offer(Capability::Snapshot)?, 1);
    let permit = desktop.accept(grant)?;
    let control = rusqlite::Connection::open(dir.join("wumode.db"))?;
    let index = rusqlite::Connection::open(dir.join("inventory.db"))?;
    control.execute_batch("BEGIN IMMEDIATE")?;
    index.execute_batch("BEGIN IMMEDIATE")?;
    let started = std::time::Instant::now();
    assert!(desktop.revoke(grant).is_err());
    assert!(!permit.valid());
    assert!(desktop.snapshot(grant).is_err());
    assert!(desktop.offer(Capability::Snapshot).is_err());
    assert!(started.elapsed() < std::time::Duration::from_secs(1));
    control.execute_batch("ROLLBACK")?;
    desktop.disconnect()?;
    desktop.disconnect()?;
    assert_eq!(
        control.query_row(
            "SELECT count(*) FROM desktop_audit WHERE action='withdrawn'",
            [],
            |r| r.get::<_, i64>(0)
        )?,
        1
    );
    let next = desktop.offer(Capability::Snapshot)?;
    assert!(desktop.accept(grant).is_err());
    assert!(desktop.accept(issue(next, 1)).is_err());
    let current = desktop.accept(issue(next, 2))?;
    assert!(current.valid());
    assert!(!permit.valid());
    Ok(())
}
#[test]
fn restored_control_snapshot_cannot_resurrect_a_permit() -> Result<()> {
    let d = tempfile::tempdir()?;
    let backup = tempfile::tempdir()?;
    let mut desktop = Desktop::open(d.path(), target())?;
    let grant = issue(desktop.offer(Capability::Snapshot)?, 1);
    let permit = desktop.accept(grant)?;
    let control = rusqlite::Connection::open(d.path().join("wumode.db"))?;
    let restored = backup.path().join("wumode.db");
    control.execute("VACUUM INTO ?1", [restored.to_str().unwrap()])?;
    control.execute_batch("BEGIN IMMEDIATE")?;
    assert!(desktop.revoke(grant).is_err());
    drop(desktop);
    assert!(!permit.valid());
    control.execute_batch("ROLLBACK")?;
    for path in [d.path(), backup.path()] {
        for _ in 0..2 {
            let mut fresh = Desktop::open(path, target())?;
            assert!(fresh.snapshot(grant).is_err());
            assert!(fresh.accept(grant).is_err());
            let next = fresh.offer(Capability::Snapshot)?;
            assert_ne!(next.challenge, grant.offer.challenge);
            assert!(fresh.accept(issue(next, 1)).is_err());
        }
        let db = rusqlite::Connection::open(path.join("wumode.db"))?;
        assert_eq!(
            db.query_row(
                "SELECT count(*) FROM desktop_audit WHERE action='closed_unconfirmed'",
                [],
                |r| r.get::<_, i64>(0)
            )?,
            1
        );
    }
    Ok(())
}
#[test]
fn desktop_reconnect_fences_older_authority() -> Result<()> {
    let d = tempfile::tempdir()?;
    let dir = d.path();
    let mut ledger = Ledger::open(dir)?;
    let mut desktop = Desktop::open(dir, target())?;
    assert!(Desktop::open(dir, target()).is_err());
    let first = issue(desktop.offer(Capability::Snapshot)?, 1);
    let read = desktop.accept(first)?;
    assert_eq!(desktop.snapshot(first)?, target());
    assert!(
        desktop
            .admit(&mut ledger, &request(first), true, |_| true)
            .is_err()
    );
    desktop.disconnect()?;
    assert!(!read.valid());
    assert!(desktop.snapshot(first).is_err());
    let offer = desktop.offer(Capability::CodexProposal)?;
    assert!(desktop.accept(first).is_err());
    assert!(desktop.accept(issue(offer, 1)).is_err());
    let second = issue(offer, 2);
    {
        let mut bad = second;
        bad.offer.target.project = [8; 16];
        assert!(desktop.accept(bad).is_err());
        bad = second;
        bad.offer.target.operator = [8; 16];
        assert!(desktop.accept(bad).is_err());
        bad = second;
        bad.offer.capability = Capability::DshProposal;
        assert!(desktop.accept(bad).is_err());
        bad = second;
        bad.expires = bad.issued;
        assert!(desktop.accept(bad).is_err());
        bad = second;
        bad.expires = bad.issued + 121;
        assert!(desktop.accept(bad).is_err());
    }
    let watch = desktop.accept(second)?;
    assert!(desktop.snapshot(second).is_err());
    assert!(desktop.revoke(first).is_err());
    assert!(watch.valid());
    let req = request(second);
    let allow = |r: &Request| r == &req;
    assert!(desktop.admit(&mut ledger, &req, true, |_| false).is_err());
    assert!(matches!(
        desktop.admit(&mut ledger, &req, false, allow)?,
        Accepted::Wait
    ));
    let Accepted::New { permit, intent } = desktop.admit(&mut ledger, &req, true, allow)? else {
        panic!()
    };
    assert_eq!(intent.lease, 2);
    assert_ne!(intent.lease, second.offer.target.revision);
    assert!(
        matches!(desktop.admit(&mut ledger,&req,true,allow)?,Accepted::Existing(phase) if phase=="intent")
    );
    let changed = Request {
        input: [44; 32],
        ..req
    };
    assert!(
        desktop
            .admit(&mut ledger, &changed, true, |_| true)
            .is_err()
    );
    ledger.record(&intent, Event::Approved, [71; 32], || permit.matches(&req))?;
    desktop.revoke(second)?;
    assert!(!permit.valid() && !watch.valid());
    assert!(
        ledger
            .receipt(
                &intent,
                wumode_file_worker::Launch { pid: 1, created: 1 },
                [66; 32],
                || permit.matches(&req)
            )
            .is_err()
    );
    drop(desktop);
    let mut after = Desktop::open(dir, target())?;
    let new = after.offer(Capability::CodexProposal)?;
    assert!(after.accept(second).is_err());
    assert!(after.accept(issue(new, 2)).is_err());
    let third = issue(new, 3);
    let permit = after.accept(third)?;
    assert!(after.admit(&mut ledger, &req, true, allow).is_err());
    assert!(
        after
            .admit(&mut ledger, &request(third), true, |_| true)
            .is_err()
    );
    drop(after);
    assert!(!permit.valid());
    Ok(())
}
#[test]
fn offline_stop_during_approval_is_generation_bound() -> Result<()> {
    let d = tempfile::tempdir()?;
    let mut ledger = Ledger::open(d.path())?;
    let mut desk = Desktop::open(d.path(), target())?;
    let g = issue(desk.offer(Capability::DshProposal)?, 1);
    let stop = desk.accept(g)?;
    let req = request(g);
    let (begin, receiver) = std::sync::mpsc::sync_channel(0);
    let (done, stopped) = std::sync::mpsc::sync_channel(0);
    let listener = stop.clone();
    let thread = std::thread::spawn(move || {
        receiver.recv().unwrap();
        listener.invalidate();
        done.send(()).unwrap();
    });
    let state = desk.admit(&mut ledger, &req, true, |_| {
        begin.send(()).unwrap();
        stopped.recv().unwrap();
        true
    });
    thread.join().unwrap();
    assert!(state.is_err());
    assert!(!stop.valid());
    desk.disconnect()?;
    let recovery = issue(desk.reconcile_offer(&req)?, 2);
    let active = desk.accept(recovery)?;
    stop.invalidate();
    assert!(active.valid());
    assert!(desk.pending(&ledger, &req)?.is_empty());
    Ok(())
}
#[test]
fn recovery_grant_cannot_relaunch_or_ack_a_different_request() -> Result<()> {
    let d = tempfile::tempdir()?;
    let mut ledger = Ledger::open(d.path())?;
    let mut desk = Desktop::open(d.path(), target())?;
    let g = issue(desk.offer(Capability::DshProposal)?, 7);
    desk.accept(g)?;
    let req = request(g);
    assert!(matches!(
        desk.admit(&mut ledger, &req, true, |_| true)?,
        Accepted::New { .. }
    ));
    let old = desk.pending(&ledger, &req)?.remove(0);
    drop(desk);
    let mut desk = Desktop::open(d.path(), target())?;
    let mut bad = req;
    bad.grant.offer.target.project = [80; 16];
    assert!(desk.reconcile_offer(&bad).is_err());
    let fresh = issue(desk.reconcile_offer(&req)?, 8);
    desk.accept(fresh)?;
    assert!(desk.snapshot(fresh).is_err());
    assert!(desk.admit(&mut ledger, &req, true, |_| true).is_err());
    assert!(
        desk.admit(&mut ledger, &request(fresh), true, |_| true)
            .is_err()
    );
    assert!(desk.acknowledge(&ledger, &req, &old).is_err());
    assert!(desk.pending(&ledger, &bad).is_err());
    bad = req;
    bad.approval = [55; 16];
    assert!(desk.pending(&ledger, &bad).is_err());
    let ack = desk.pending(&ledger, &req)?.remove(0);
    assert_eq!((ack.source_epoch, ack.epoch), (7, 8));
    desk.acknowledge(&ledger, &req, &ack)?;
    assert!(desk.acknowledge(&ledger, &req, &ack).is_err());
    Ok(())
}
#[test]
fn lost_and_reordered_ack_survive_reopen_without_relaunch() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let mut ledger = Ledger::open(root)?;
    let mut desk = Desktop::open(root, target())?;
    let g = issue(desk.offer(Capability::DshProposal)?, 1);
    desk.accept(g)?;
    let req = request(g);
    let Accepted::New { permit, intent } = desk.admit(&mut ledger, &req, true, |_| true)? else {
        panic!()
    };
    ledger.record(&intent, Event::Approved, [71; 32], || permit.matches(&req))?;
    let sent = desk.pending(&ledger, &req)?;
    assert_eq!(sent.len(), 2);
    drop(desk);
    drop(ledger);
    assert!(!permit.valid());
    let mut ledger = Ledger::open(root)?;
    let mut desk = Desktop::open(root, target())?;
    let reconcile = issue(desk.reconcile_offer(&req)?, 2);
    desk.accept(reconcile)?;
    assert!(
        desk.admit(&mut ledger, &req, true, |_| panic!("reapproval"))
            .is_err()
    );
    let replay = desk.pending(&ledger, &req)?;
    assert_eq!(replay.len(), sent.len());
    for (past, next) in sent.iter().zip(&replay) {
        assert_eq!(
            (
                past.request,
                past.seq,
                &past.event,
                past.source_epoch,
                past.source_lease
            ),
            (
                next.request,
                next.seq,
                &next.event,
                next.source_epoch,
                next.source_lease
            )
        );
        assert_ne!(past.lease, next.lease);
        assert!(desk.acknowledge(&ledger, &req, past).is_err());
    }
    assert!(desk.acknowledge(&ledger, &req, &replay[1]).is_err());
    assert_eq!(desk.pending(&ledger, &req)?, replay);
    for ack in replay {
        desk.acknowledge(&ledger, &req, &ack)?;
        assert!(desk.acknowledge(&ledger, &req, &ack).is_err());
    }
    assert!(desk.pending(&ledger, &req)?.is_empty());
    assert!(desk.admit(&mut ledger, &req, true, |_| true).is_err());
    Ok(())
}
#[test]
fn recovery_requires_an_atomic_matching_local_record() -> Result<()> {
    let d = tempfile::tempdir()?;
    let mut ledger = Ledger::open(d.path())?;
    let mut desk = Desktop::open(d.path(), target())?;
    let g = issue(desk.offer(Capability::DshProposal)?, 1);
    desk.accept(g)?;
    let req = request(g);
    let db = rusqlite::Connection::open(d.path().join("wumode.db"))?;
    db.execute_batch(
        "CREATE TRIGGER reject_frame BEFORE INSERT ON desktop_requests
        BEGIN SELECT RAISE(ABORT, 'fault'); END;",
    )?;
    assert!(desk.admit(&mut ledger, &req, true, |_| true).is_err());
    assert!(desk.recovery_request(&ledger).is_err());
    for table in ["turns", "turn_events", "desktop_requests"] {
        assert_eq!(
            db.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r
                .get::<_, i64>(0))?,
            0
        );
    }
    db.execute_batch("DROP TRIGGER reject_frame")?;
    assert!(matches!(
        desk.admit(&mut ledger, &req, true, |_| true)?,
        Accepted::New { .. }
    ));
    drop(desk);
    drop(ledger);
    let mut ledger = Ledger::open(d.path())?;
    let mut moved = target();
    moved.revision += 1;
    assert!(
        Desktop::open(d.path(), moved)?
            .recovery_request(&ledger)
            .is_err()
    );
    let desk = Desktop::open(d.path(), target())?;
    assert_eq!(desk.recovery_request(&ledger)?, req);
    assert!(desk.admit(&mut ledger, &req, true, |_| true).is_err());
    let mut changed = req;
    changed.approval = [55; 16];
    for bad in [serde_json::to_vec(&changed)?, vec![0]] {
        db.execute("UPDATE desktop_requests SET frame=?", [bad])?;
        assert!(desk.recovery_request(&ledger).is_err());
    }
    db.execute("DELETE FROM desktop_requests", [])?;
    assert!(desk.recovery_request(&ledger).is_err());
    Ok(())
}
#[test]
fn fresh_poll_is_mandatory_and_failure_is_sticky() -> Result<()> {
    let d = tempfile::tempdir()?;
    let mut desk = Desktop::open(d.path(), target())?;
    for mode in 1..=4 {
        let g = issue(desk.offer(Capability::DshProposal)?, mode);
        let watch = desk.accept(g)?;
        let req = request(g);
        let mut bad = req;
        bad.input = [98; 32];
        let valid = || Ok(serde_json::to_vec(&req)?);
        assert!(watch.confirm_delivery(&req, valid()));
        let reply = match mode {
            1 => Err("offline".into()),
            2 => Ok(serde_json::to_vec(&bad)?),
            3 => Ok(br#"{"cancel_requested":true}"#.to_vec()),
            _ => Ok(vec![0; 4097]),
        };
        assert!(!watch.confirm_delivery(&req, reply));
        assert!(!watch.confirm_delivery(&req, valid()));
        desk.disconnect()?;
    }
    Ok(())
}
#[test]
fn pending_and_accepted_revocation_across_capabilities() -> Result<()> {
    for capability in [
        Capability::Snapshot,
        Capability::CodexProposal,
        Capability::CodexFilterChange,
        Capability::CodexNativeCheck,
        Capability::DshNativeCheck,
        Capability::DshApiCheck,
        Capability::AgyNativeCheck,
        Capability::CodexText,
        Capability::DshApiText,
        Capability::AgyText,
        Capability::DshProposal,
    ] {
        let d = tempfile::tempdir()?;
        let mut desk = Desktop::open(d.path(), target())?;
        let pending = issue(desk.offer(capability)?, 1);
        desk.disconnect()?;
        assert!(desk.accept(pending).is_err());
        let next = issue(desk.offer(capability)?, 2);
        assert!(desk.accept(pending).is_err());
        for lifetime in [0, 300, 900] {
            let bad = Grant {
                expires: next.issued + lifetime,
                ..next
            };
            assert!(desk.accept(bad).is_err());
        }
        let mut altered = next;
        altered.offer.target.operator = [33; 16];
        assert!(desk.accept(altered).is_err());
        let permit = desk.accept(next)?;
        assert!(desk.revoke(pending).is_err());
        assert!(permit.valid());
        desk.revoke(next)?;
        assert!(!permit.valid());
        assert!(desk.accept(next).is_err());
        assert!(desk.revoke(next).is_err());
        let renewal = issue(desk.offer(capability)?, 3);
        let mut changed = renewal;
        changed.offer.target.execution = [44; 16];
        assert!(desk.accept(changed).is_err());
        assert!(desk.accept(renewal)?.valid());
        assert!(!permit.valid());
    }
    Ok(())
}
#[test]
fn routes_reject_operation_smuggling() -> Result<()> {
    let d = tempfile::tempdir()?;
    let mut desk = Desktop::open(d.path(), target())?;
    let req = request(issue(desk.offer(Capability::Snapshot)?, 1));
    let mut v = serde_json::to_value(req)?;
    assert_eq!(Request::parse(&serde_json::to_vec(&v)?)?, req);
    for name in [
        "read",
        "write",
        "command",
        "push",
        "lease_override",
        "token",
        "profile",
        "approved",
    ] {
        v[name] = true.into();
        assert!(Request::parse(&serde_json::to_vec(&v)?).is_err());
        v.as_object_mut().unwrap().remove(name);
    }
    v["grant"]["offer"]["capability"] = "push".into();
    assert!(Request::parse(&serde_json::to_vec(&v)?).is_err());
    assert!(Request::parse(&[0; 4097]).is_err());
    Ok(())
}
