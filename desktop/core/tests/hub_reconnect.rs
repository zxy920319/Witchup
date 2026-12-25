//! Run with the isolated Hub device matrix only. No credentials or host pairing.
use std::{
    fs,
    io::Write,
    time::{Duration, Instant},
};
use wumode_core::{
    Result,
    coordinator::{Event, Ledger},
    delegation::*,
};

#[test]
#[ignore = "requires the matching disposable Hub matrix"]
fn reconnect_after_missing_responses() -> Result<()> {
    let exchange = std::path::PathBuf::from(
        wumode_core::names::env_var_os("WUMODE_TEST_EXCHANGE", "WITCHUP_TEST_EXCHANGE").ok_or("missing exchange")?,
    );
    let send = |name: &str, data: Vec<u8>| -> Result<()> {
        let part = exchange.join(format!("{name}.part"));
        let mut f = fs::File::create_new(&part)?;
        f.write_all(&data)?;
        drop(f);
        fs::rename(part, exchange.join(name))?;
        Ok(())
    };
    let read = |name: &str| -> Result<Vec<u8>> {
        let at = Instant::now();
        let path = exchange.join(name);
        while !path.exists() {
            if at.elapsed() > Duration::from_secs(45) {
                return Err(format!("missing {name}").into());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let info = fs::symlink_metadata(&path)?;
        if !info.is_file() || info.len() > 8192 {
            return Err("invalid frame".into());
        }
        Ok(fs::read(path)?)
    };
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path();
    let target: Target = serde_json::from_slice(&read("target")?)?;
    let mut ledger = Ledger::open(dir)?;
    let mut desk = Desktop::open(dir, target)?;
    send(
        "offer",
        serde_json::to_vec(&desk.offer(Capability::DshProposal)?)?,
    )?;
    let req = Request::parse(&read("request")?)?;
    desk.accept(req.grant)?;
    let Accepted::New { permit, intent } = desk.admit(&mut ledger, &req, true, |_| true)? else {
        return Err("unexpected replay".into());
    };
    ledger.record(&intent, Event::Approved, [71; 32], || permit.matches(&req))?;
    let sent = desk.pending(&ledger, &req)?;
    send("sent", serde_json::to_vec(&sent)?)?;
    assert_eq!(read("disconnected")?, b"true");
    drop(desk);
    drop(ledger);
    assert!(!permit.valid());
    wumode_core::recover(dir)?;
    wumode_core::recover(dir)?;
    let mut ledger = Ledger::open(dir)?;
    let mut desk = Desktop::open(dir, target)?;
    assert_eq!(desk.recovery_request(&ledger)?, req);
    send(
        "reconnect",
        serde_json::to_vec(&desk.reconcile_offer(&req)?)?,
    )?;
    desk.accept(serde_json::from_slice(&read("grant")?)?)?;
    assert!(
        desk.admit(&mut ledger, &req, true, |_| panic!("reapproval"))
            .is_err()
    );
    let replay = desk.pending(&ledger, &req)?;
    assert_eq!(replay.len(), 3);
    assert_eq!(replay[2].event, "uncertain");
    send("replay", serde_json::to_vec(&replay)?)?;
    let acks: Vec<Receipt> = serde_json::from_slice(&read("acks")?)?;
    assert_eq!(acks, replay);
    for ack in acks {
        desk.acknowledge(&ledger, &req, &ack)?;
    }
    assert!(desk.pending(&ledger, &req)?.is_empty());
    let db = rusqlite::Connection::open(dir.join("wumode.db"))?;
    let count: i64 = db.query_row(
        "SELECT count(*) FROM turns WHERE execution=? AND request=? AND phase='unknown'",
        rusqlite::params![target.execution, req.request],
        |r| r.get(0),
    )?;
    assert_eq!(count, 1);
    send("verified", b"true".to_vec())
}
