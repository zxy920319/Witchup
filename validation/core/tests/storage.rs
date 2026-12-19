use desktop_probe::{Decision, Gate, begin, control};
use rusqlite::{Connection, Result};
use std::{
    io::{BufRead, BufReader, Write},
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

fn inventory(path: &std::path::Path) -> Result<Connection> {
    let c = Connection::open(path.join("inventory.db"))?;
    c.execute_batch("PRAGMA journal_mode=WAL;CREATE TABLE snapshot(item TEXT PRIMARY KEY);INSERT INTO snapshot VALUES('old')")?;
    Ok(c)
}
#[test]
fn av03_interrupted_worker() -> Result<()> {
    let dir = tempfile::tempdir().unwrap();
    let mut db = inventory(dir.path())?;
    let gate = Gate::default();
    let mut previous = "old";
    for (input, cancel) in [
        ("scan", true),
        ("scan a", true),
        ("scan incompatible", true),
        ("scan a a end", false),
        ("scan a b end", false),
        ("scan a", true),
        ("scan a b end", false),
    ] {
        let permit = gate.authorize();
        let mut child = Command::new(env!("CARGO_BIN_EXE_worker"))
            .current_dir(dir.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        let mut frames = vec![];
        for msg in input.split_whitespace() {
            writeln!(child.stdin.as_mut().unwrap(), "{msg}").unwrap();
            frames.push(lines.next().unwrap().unwrap());
        }
        let visible = db.query_row("SELECT count(*) FROM snapshot", [], |r| {
            r.get::<_, usize>(0)
        });
        if cancel {
            gate.revoke();
            child.kill().unwrap();
        }
        drop(child.stdin.take());
        let ok = child.wait().unwrap().success();
        assert_eq!(visible?, previous.split(',').count());
        if ok && gate.accepts(permit) && frames == ["v1:begin", "v1:a", "v1:b", "v1:end"] {
            let tx = db.transaction()?;
            tx.execute("DELETE FROM snapshot", [])?;
            for frame in &frames[1..3] {
                tx.execute("INSERT INTO snapshot VALUES(?)", [&frame[3..]])?;
            }
            tx.commit()?;
        }
        let actual: String = db.query_row(
            "SELECT group_concat(item,',') FROM (SELECT item FROM snapshot ORDER BY item)",
            [],
            |r| r.get(0),
        )?;
        if input == "scan a b end" {
            previous = "a,b"
        }
        assert_eq!(actual, previous);
    }
    Ok(())
}

#[test]
fn av04_revoke_before_persistence() -> Result<()> {
    let dir = tempfile::tempdir().unwrap();
    let gate = Gate::default();
    let p = gate.authorize();
    let db = control(dir.path())?;
    db.busy_timeout(Duration::ZERO)?;
    let lock = control(dir.path())?;
    lock.execute_batch("BEGIN IMMEDIATE")?;
    let mut idx = inventory(dir.path())?;
    let writes = Arc::new(AtomicUsize::new(0));
    let progress = writes.clone();
    let (send, recv) = std::sync::mpsc::channel();
    let writer = std::thread::spawn(move || {
        for i in 0..10 {
            let tx = idx.transaction().unwrap();
            for j in 0..32 {
                tx.execute("INSERT INTO snapshot VALUES(?)", [format!("{i}-{j}")])
                    .unwrap();
            }
            tx.commit().unwrap();
            progress.fetch_add(1, Ordering::SeqCst);
            if i == 0 {
                send.send(()).unwrap()
            }
        }
    });
    recv.recv_timeout(Duration::from_secs(3)).unwrap();
    let start = Instant::now();
    gate.revoke();
    assert_eq!(begin(&db, &gate, p, "late")?, Decision::Denied);
    let elapsed = start.elapsed();
    let err = db
        .execute("INSERT INTO audit VALUES('revoked')", [])
        .unwrap_err();
    assert_eq!(
        err.sqlite_error_code(),
        Some(rusqlite::ErrorCode::DatabaseBusy)
    );
    assert!(!gate.accepts(p));
    assert_eq!(db.total_changes(), 0);
    drop(db);
    lock.execute_batch("ROLLBACK")?;
    let db = control(dir.path())?;
    let fresh = Gate::default();
    assert_eq!(begin(&db, &fresh, p, "late")?, Decision::Denied);
    db.execute("INSERT INTO audit VALUES('revoked')", [])?;
    writer.join().unwrap();
    assert_eq!(writes.load(Ordering::SeqCst), 10);
    println!("gate -> denied {elapsed:?}; control busy -> restart denied -> audit; 10 x 32 rows");
    Ok(())
}

// Negative control. A cooperative protocol alone does not isolate a worker.
#[test]
fn av03_same_token_can_open_synthetic_files_for_write() {
    let dir = tempfile::Builder::new()
        .prefix("probe057-")
        .tempdir()
        .unwrap();
    let _db = inventory(dir.path()).unwrap();
    std::fs::write(dir.path().join("sample"), b"dummy").unwrap();
    let status = Command::new(env!("CARGO_BIN_EXE_fixture"))
        .arg("check-access")
        .current_dir(dir.path())
        .status()
        .unwrap();
    assert!(
        status.success(),
        "isolation changed: review the negative control"
    );
}
