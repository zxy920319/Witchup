use desktop_probe::{Decision, Gate, begin, control};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

#[derive(Debug, PartialEq)]
enum Outcome {
    Verified,
    Refused,
    Unknown,
}
// Synthetic protocol samples only. No raw fields escape this adapter.
fn classify(input: impl std::io::Read, terminal: &str, exit: bool, effect: bool) -> Outcome {
    let mut stream = BufReader::new(input.take(4097));
    let mut total = 0;
    let mut done = false;
    loop {
        let mut frame = vec![];
        let Ok(n) = stream.read_until(b'\n', &mut frame) else {
            return Outcome::Unknown;
        };
        if n == 0 {
            break;
        }
        total += n;
        if total > 4096 || done || !frame.ends_with(b"\n") {
            return Outcome::Unknown;
        }
        let Ok(v) = serde_json::from_slice::<Value>(&frame) else {
            return Outcome::Unknown;
        };
        if v["denied"] == true || v["is_error"] == true || v["type"] == "error" {
            return Outcome::Refused;
        }
        match v["type"].as_str() {
            Some("started" | "progress" | "waiting") => (),
            Some(t) if t == terminal => done = true,
            _ => return Outcome::Unknown,
        }
    }
    if done && exit && effect {
        Outcome::Verified
    } else {
        Outcome::Unknown
    }
}

#[test]
fn av07_six_replays() {
    use Outcome::*;
    for (tool, end) in [
        ("codex", "turn.completed"),
        ("dsh", "final"),
        ("agy", "result"),
        ("claude", "result"),
        ("gemini", "result"),
        ("opencode", "step_finish"),
    ] {
        let ok = format!("{}\n{}\n", json!({"type":"started"}), json!({"type":end}));
        let denied = format!("{}\n", json!({"type":end,"denied":true}));
        for (raw, exit, effect, want) in [
            (ok.as_str(), true, true, Verified),
            (ok.as_str(), false, true, Unknown),
            (ok.as_str(), true, false, Unknown),
            (&denied, true, false, Refused),
            ("{\"type\":\"waiting\"}\n", true, false, Unknown),
            ("{\"type\":\"error\"}\n", false, false, Refused),
            ("{", true, true, Unknown),
            ("{\"type\":\"v99\"}\n", true, true, Unknown),
            (&"x".repeat(4097), true, true, Unknown),
        ] {
            let pref = std::io::BufReader::with_capacity(2, raw.as_bytes());
            assert_eq!(classify(pref, end, exit, effect), want, "{tool}");
        }
    }
}
#[test]
fn av07_fixture_registry() {
    let temp = tempfile::Builder::new()
        .prefix("工具 path ")
        .tempdir()
        .unwrap();
    let path = temp.path().join("fixture.exe");
    let source = env!("CARGO_BIN_EXE_fixture");
    fs::copy(source, &path).unwrap();
    let expected = Sha256::digest(fs::read(source).unwrap());
    let trusted = || fs::read(&path).is_ok_and(|bytes| Sha256::digest(bytes) == expected);
    assert!(trusted());
    let mut proc = Command::new(&path)
        .arg("leaf")
        .current_dir(temp.path())
        .stdin(Stdio::null())
        .spawn()
        .unwrap();
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(40) {
        assert!(proc.try_wait().unwrap().is_none());
        std::thread::sleep(Duration::from_millis(5))
    }
    proc.kill().unwrap();
    assert!(!proc.wait().unwrap().success());
    fs::write(&path, b"replacement").unwrap();
    assert!(!trusted());
    fs::rename(&path, temp.path().join("disabled")).unwrap();
    assert!(!trusted());
    assert_eq!(
        Command::new(source).arg("invalid").status().unwrap().code(),
        Some(2)
    );
}

// Invoke this same test executable as a sacrificial host. Crash after durable
// intent, after launch before receipt, or after the single expected write.
#[test]
#[ignore = "subprocess entry point"]
fn host_process() {
    let stage = std::env::var("PROBE057_STAGE").unwrap();
    let dir = std::env::current_dir().unwrap();
    assert!(
        dir.file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("probe057-")
    );
    let db = control(&dir).unwrap();
    let gate = Gate::default();
    let p = gate.authorize();
    assert_eq!(begin(&db, &gate, p, "request").unwrap(), Decision::New);
    if stage == "intent" {
        std::process::exit(31)
    }
    let mut proc = Command::new(env!("CARGO_BIN_EXE_fixture"))
        .arg("receipt")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut out = BufReader::new(proc.stdout.take().unwrap());
    let mut ready = String::new();
    out.read_line(&mut ready).unwrap();
    assert_eq!(ready.trim(), "ready");
    if stage == "launch" {
        std::process::exit(32)
    }
    proc.stdin.take().unwrap().write_all(b"1").unwrap();
    assert!(proc.wait().unwrap().success());
    assert_eq!(
        classify(
            out,
            "turn.completed",
            true,
            fs::read("effect").unwrap() == b"once"
        ),
        Outcome::Verified
    );
    if stage == "effect" {
        std::process::exit(33)
    }
    db.execute(
        "UPDATE intents SET state='completed' WHERE id='request'",
        [],
    )
    .unwrap();
    std::process::exit(34)
}

#[derive(Clone, Copy, PartialEq, Debug)]
struct Identity {
    device: u8,
    execution: u8,
    request: u8,
    pid: u32,
    creation: u64,
}
#[test]
fn av08_av11_recovery() {
    for (stage, code) in [
        ("intent", 31),
        ("launch", 32),
        ("effect", 33),
        ("lost_ack", 34),
    ] {
        let dir = tempfile::Builder::new()
            .prefix("probe057-")
            .tempdir()
            .unwrap();
        let status = Command::new(std::env::current_exe().unwrap())
            .args(["--ignored", "--exact", "host_process"])
            .current_dir(dir.path())
            .env("PROBE057_STAGE", stage)
            .status()
            .unwrap();
        assert_eq!(status.code(), Some(code));
        let db = control(dir.path()).unwrap();
        let gate = Gate::default();
        let p = gate.authorize();
        for _ in 0..2 {
            assert_eq!(
                begin(&db, &gate, p, "request").unwrap(),
                Decision::Reconcile
            )
        }
        let read = |name| fs::read(dir.path().join(name)).unwrap_or_default();
        assert_eq!(read("starts").len(), usize::from(stage != "intent"));
        assert_eq!(read("effect").len(), if code >= 33 { 4 } else { 0 });
        let old = Identity {
            device: 1,
            execution: 1,
            request: 1,
            pid: 42,
            creation: 123,
        };
        let reused = Identity {
            creation: 124,
            ..old
        };
        let handoff = Identity {
            device: 2,
            execution: 2,
            ..old
        };
        let mut reports = std::collections::HashSet::new();
        let mut reconcile = |observed: Identity, owner: Identity, online: bool| {
            if !online {
                return "offline";
            }
            if observed != old || owner != old {
                db.execute("INSERT INTO audit VALUES('identity conflict')", [])
                    .unwrap();
                return "conflict";
            }
            let state: String = db
                .query_row("SELECT state FROM intents WHERE id='request'", [], |r| {
                    r.get(0)
                })
                .unwrap();
            if state != "completed" {
                return "unknown";
            }
            reports.insert((old.request, old.execution));
            "receipt"
        };
        assert_eq!(reconcile(old, old, false), "offline");
        assert_eq!(reconcile(reused, old, true), "conflict");
        for _ in 0..2 {
            assert_eq!(
                reconcile(old, old, true),
                if code == 34 { "receipt" } else { "unknown" }
            )
        }
        assert_eq!(reconcile(old, handoff, true), "conflict");
        assert_eq!(reports.len(), usize::from(code == 34));
        assert_eq!(
            db.query_row("SELECT count(*) FROM audit", [], |r| r.get::<_, usize>(0))
                .unwrap(),
            2
        );
        let mut hub = Hub::default();
        assert!(hub.claim(old, "desktop"));
        assert!(!hub.claim(old, "skill"));
        hub.merged = true;
        assert!(!hub.accepted);
        hub.owner = Some(handoff);
        assert!(!hub.write(old));
        assert_eq!(hub.conflicts, vec![old, old]);
    }
}

#[derive(Default)]
struct Hub {
    owner: Option<Identity>,
    merged: bool,
    accepted: bool,
    conflicts: Vec<Identity>,
}
impl Hub {
    fn claim(&mut self, who: Identity, reporter: &str) -> bool {
        if self.owner.is_some() || reporter != "desktop" {
            self.conflicts.push(who);
            return false;
        }
        self.owner = Some(who);
        true
    }
    fn write(&mut self, who: Identity) -> bool {
        if self.owner != Some(who) {
            self.conflicts.push(who);
            return false;
        }
        true
    }
}
