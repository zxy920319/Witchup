use sha2::{Digest, Sha256};
use std::fs;
use witchup_core::{Grant, Image, Result, history, page, recover, scan};

#[test]
fn external_sessions_are_outside_scan_and_recovery() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let data = tempfile::tempdir()?;
    let root = data.path();
    for denied in [
        r"\\invalid.invalid\share",
        r"\\?\UNC\invalid.invalid\share",
        r"\\.\PhysicalDrive0",
    ] {
        let path = std::path::Path::new(denied);
        assert!(Grant::local(path, &[], false).is_err());
        assert!(Grant::local(root, &[path.to_owned()], false).is_err());
    }
    let state = dir.path();
    let path = std::env::current_exe()?
        .ancestors()
        .find(|p| p.ends_with("debug") || p.ends_with("release"))
        .unwrap()
        .join("witchup-file-worker.exe");
    let image = Image {
        digest: Sha256::digest(fs::read(&path)?).into(),
        path,
    };
    let marker = "external-marker-76934";
    for home in [".CoDeX", ".dsh", "custom"] {
        let session = root.join(home).join("sessions");
        fs::create_dir_all(&session)?;
        fs::write(session.join(format!("{marker}.jsonl")), marker)?;
        fs::write(root.join(home).join(format!("{marker}.txt")), marker)?;
        assert!(Grant::local(&session, &[], true).is_err());
    }
    fs::write(root.join("history.jsonl"), marker)?;
    for private in [
        "sessions-index.json",
        "Sessions-Index.JSONL",
        "session-index.json",
        "sessions_index.json",
        ".credentials.yaml",
        "credentials.YML",
        "vault.sqlite3-wal",
        "index.db-shm",
        "state.sqlite-journal",
    ] {
        fs::write(root.join(private), marker)?;
    }
    fs::write(root.join("visible"), "data")?;
    let grant = |hash| Grant::inventory(root, state, &[root.join("custom")], hash);
    assert!(Grant::inventory(root, state, &[root.to_owned()], true).is_err());
    assert!(Grant::inventory(root, state, &[state.to_owned()], true).is_err());
    assert!(Grant::local(&root.join("custom"), &[root.join("custom")], true).is_err());
    recover(state)?;
    for hash in [false, true] {
        let scoped = grant(hash)?;
        assert!(fs::rename(root.join("custom"), root.join("renamed")).is_err());
        let result = scan(state, &image, &scoped, |_| {})?;
        assert_eq!((result.files, result.excluded, result.bytes), (1, 13, 4));
        assert_eq!(page(state, result.id, "", 0)?[0].path, "visible");
        assert!(page(state, result.id, marker, 0)?.is_empty());
        recover(state)?;
    }
    let reconciled = witchup_core::scan_reconciled(state, &image, &grant(true)?, |_| {})?;
    assert_eq!(reconciled.files, 1);
    assert_eq!(
        witchup_core::space_page(state, reconciled.id, "", "", false, 0)?[0].name,
        "visible"
    );
    assert!(witchup_core::model_page(state, reconciled.id, marker, 0)?.is_empty());
    let g = grant(true)?;
    let held = rusqlite::Connection::open(state.join("inventory.db"))?;
    held.execute_batch("BEGIN IMMEDIATE")?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::scope(|s| -> Result<()> {
        let run = s.spawn(|| {
            scan(state, &image, &g, |p| {
                if p.files == 0 {
                    let _ = tx.send(());
                }
            })
        });
        rx.recv_timeout(std::time::Duration::from_secs(8))?;
        let start = std::time::Instant::now();
        g.revoke();
        let elapsed = start.elapsed();
        assert!(!g.active());
        // Control writes must succeed before the inventory writer is released.
        let control = rusqlite::Connection::open(state.join("witchup.db"))?;
        control.execute_batch("BEGIN IMMEDIATE; ROLLBACK")?;
        held.execute_batch("ROLLBACK")?;
        assert!(run.join().unwrap().is_err());
        println!("revoke with inventory writer held {elapsed:?}");
        Ok(())
    })?;
    drop(held);
    recover(state)?;
    assert_eq!(history(state)?[0].status, "cancelled");
    for e in fs::read_dir(state)? {
        let data = fs::read(e?.path())?;
        for forbidden in [marker.as_bytes(), Sha256::digest(marker).as_slice()] {
            assert!(!data.windows(forbidden.len()).any(|x| x == forbidden));
        }
    }
    for home in [".CoDeX", ".dsh", "custom"] {
        assert_eq!(
            fs::read_to_string(
                root.join(home)
                    .join("sessions")
                    .join(format!("{marker}.jsonl"))
            )?,
            marker
        );
    }
    Ok(())
}

// A separate synthetic owner keeps its index and transcript unavailable for
// the whole exercise. No account, external terminal, or API call is involved.
#[test]
#[ignore = "disposable helper for independent_owners"]
fn fixture_owner() -> Result<()> {
    use std::{
        io::{Read, Write},
        os::windows::fs::OpenOptionsExt,
    };
    let root = std::env::current_dir()?;
    if !root
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .starts_with("probe057-")
    {
        return Err("fixture required".into());
    }
    let mut locks = Vec::new();
    for home in [".CoDeX", ".dsh"] {
        for name in [
            "session_index.jsonl",
            "sessions-index.json",
            "sessions/transcript.jsonl",
            "history.jsonl",
        ] {
            locks.push(
                fs::File::options()
                    .read(true)
                    .share_mode(0)
                    .open(root.join(home).join(name))?,
            );
        }
    }
    println!("fixture-ready");
    std::io::stdout().flush()?;
    let mut byte = [0];
    std::io::stdin().read_exact(&mut byte)?;
    assert_eq!(byte, [1]);
    Ok(())
}

#[test]
fn independent_owners() -> Result<()> {
    use std::{
        io::{BufRead, BufReader, Write},
        process::{Command, Stdio},
    };
    use witchup_core::{
        coordinator::Ledger,
        delegation::{Desktop, Target},
        migration::review_backups,
        monitor::Local,
        tools::proposal,
    };
    let root = tempfile::Builder::new().prefix("probe057-").tempdir()?;
    let state = tempfile::tempdir()?;
    let dir = state.path();
    let marker = "private-conversation-fixture-8ef619";
    let backups = root.path().join("jobs.json");
    fs::write(&backups, b"{}")?;
    for home in [".CoDeX", ".dsh"] {
        let d = root.path().join(home);
        fs::create_dir_all(d.join("sessions"))?;
        for name in [
            "session_index.jsonl",
            "sessions-index.json",
            "sessions/transcript.jsonl",
            "history.jsonl",
        ] {
            fs::write(d.join(name), marker)?;
        }
        fs::write(d.join("jobs.json"), b"{}")?;
    }
    let exe = std::env::current_exe()?;
    let path = exe
        .ancestors()
        .find(|p| p.ends_with("debug") || p.ends_with("release"))
        .unwrap()
        .join("witchup-file-worker.exe");
    let image = Image {
        digest: Sha256::digest(fs::read(&path)?).into(),
        path,
    };
    let mut child = Command::new(exe)
        .env_clear()
        .env("SystemRoot", std::env::var_os("SystemRoot").unwrap())
        .args(["--ignored", "--exact", "fixture_owner", "--nocapture"])
        .current_dir(root.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let mut output = BufReader::new(child.stdout.take().unwrap());
    assert!(
        (&mut output)
            .lines()
            .map_while(|line| line.ok())
            .any(|line| line.ends_with("fixture-ready"))
    );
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
    for _ in 0..2 {
        recover(dir)?;
        let ledger = Ledger::open(dir)?;
        let mut desk = Desktop::open(dir, target)?;
        assert!(desk.recovery_request(&ledger).is_err());
        assert!(proposal::recent(dir)?.is_empty());
        assert!(proposal::latest(dir, None)?.is_none());
        assert!(proposal::selected(dir, target.execution).is_err());
        let mut local = Local::default();
        let token = local.start();
        assert!(local.read(token).is_some());
        local.end(token);
        assert!(local.read(token).is_none());
        for home in [".CoDeX", ".dsh"] {
            assert!(
                review_backups(&[root.path().join(home).join("jobs.json")], false, || true)
                    .is_err()
            );
        }
        assert_eq!(
            review_backups(std::slice::from_ref(&backups), false, || true)?.records,
            0
        );
        let grant = Grant::local(root.path(), &[], true)?;
        let scan = witchup_core::scan_reconciled(dir, &image, &grant, |_| {})?;
        assert_eq!((scan.files, scan.excluded, scan.errors), (1, 2, 0));

        let config =
            r#"{"mcpServers":{"testing":{"enabled":true}},"mcp":{"testing":{"enabled":true}}}"#;
        let result = witchup_core::tools::environment::review(dir, scan.id, config)?;
        let json = serde_json::to_value(result)?;
        let items = json["items"].as_array().unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[1]["name"], "testing");
        assert!(!json.to_string().contains(marker));
        grant.revoke();
        desk.disconnect()?;
        assert!(child.try_wait()?.is_none());
    }
    child.stdin.take().unwrap().write_all(&[1])?;
    assert!(child.wait()?.success());
    for e in fs::read_dir(dir)? {
        let bytes = fs::read(e?.path())?;
        for forbidden in [marker.as_bytes(), Sha256::digest(marker).as_slice()] {
            assert!(!bytes.windows(forbidden.len()).any(|v| v == forbidden));
        }
    }
    Ok(())
}
