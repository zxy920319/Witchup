use super::*;
use std::cell::Cell;
#[test]
#[ignore = "explicit read-only local Docker inventory, aggregate counts only"]
fn local_pipe() -> Result<()> {
    cli(&|| true, |q| {
        let state = inspect(q)?;
        // Compare the old JSON projection against the actual tabular inventory.
        // Never log a name, ID, state, size or raw command response on mismatch.
        let mut baseline = Vec::new();
        for (kind, args) in [
            (
                "container",
                &["ps", "-a", "--no-trunc", "-s", "--format", "{{json .}}"][..],
            ),
            (
                "image",
                &["image", "ls", "--no-trunc", "--format", "{{json .}}"][..],
            ),
            ("volume", &["volume", "ls", "--format", "{{json .}}"][..]),
        ] {
            for line in q(args)?.lines() {
                let v: serde_json::Value = serde_json::from_str(line)?;
                let field = |key: &str| v[key].as_str().unwrap_or("");
                let row = match kind {
                    "container" => [field("ID"), field("Names"), field("Size"), field("State")]
                        .map(str::to_owned),
                    "image" => [
                        field("ID").to_owned(),
                        format!("{}:{}", field("Repository"), field("Tag")),
                        field("Size").to_owned(),
                        "-".into(),
                    ],
                    _ => [field("Name"), field("Name"), "-", field("Driver")].map(str::to_owned),
                };
                baseline.push((kind, row));
            }
        }
        let mut current = state
            .rows
            .iter()
            .map(|r| {
                (
                    r.kind,
                    [
                        r.id.clone(),
                        r.name.clone(),
                        r.size.clone(),
                        r.state.clone(),
                    ],
                )
            })
            .collect::<Vec<_>>();
        baseline.sort();
        current.sort();
        assert!(baseline == current, "local inventory differs across reads");
        let mut totals = Vec::new();
        for line in q(&["system", "df", "--format", "{{json .}}"])?.lines() {
            let v: serde_json::Value = serde_json::from_str(line)?;
            totals.push(["Type", "TotalCount", "Size", "Reclaimable"].map(|k| {
                v[k].as_str()
                    .map_or_else(|| v[k].to_string(), str::to_owned)
            }));
        }
        assert!(state.totals == totals, "local totals differ across reads");
        assert!(state.engine == engine(q)?);
        println!(
            "matched rows={} groups={}",
            state.rows.len(),
            state.totals.len()
        );
        Ok(())
    })
}

#[test]
fn guarded_actions() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path();
    let removed = Cell::new(false);
    let referenced = Cell::new(false);
    let changed = Cell::new(false);
    let caches = Cell::new(vec![719, 721]);
    let q = |a: &[&str]| -> Result<String> {
        let result = match a {
            ["info", ..] => "engine-123",
            ["ps", "-a", ..] => return Ok(format!("{}\tbusy\t45MB\trunning\n", "a".repeat(64))),
            ["image", "ls", ..] => "",
            ["volume", "ls", ..] => {
                if removed.get() {
                    ""
                } else {
                    "generated\tgenerated\t-\tlocal\n"
                }
            }
            ["volume", "inspect", ..] => {
                if changed.get() {
                    "2026-02-01"
                } else {
                    "2026-01-01"
                }
            }
            ["ps", "-aq", "--filter", "volume=generated"] => {
                if referenced.get() {
                    "in-use"
                } else {
                    ""
                }
            }
            ["volume", "rm", "generated"] => {
                assert!(!removed.replace(true));
                "generated"
            }
            ["system", "df", ..] => "Build Cache\t2\t10MB\t10MB\n",
            ["builder", "prune", "--filter", "until=720h", "--force"] => {
                let mut ages = caches.take();
                ages.retain(|age| *age <= 720);
                caches.set(ages);
                "ok"
            }
            _ => panic!("unexpected command"),
        };
        Ok(result.to_owned())
    };
    let view = inspect(&q)?;
    let run = |index, yes| view.perform(&q, dir, index, 30, &|| true, |_| yes);
    assert!(run(Some(0), true).is_err());
    referenced.set(true);
    assert!(run(Some(1), true).is_err());
    referenced.set(false);
    assert_eq!(run(Some(1), false)?.status, "cancelled");
    assert!(
        view.perform(&q, dir, Some(1), 30, &|| true, |_| {
            changed.set(true);
            true
        })
        .is_err()
    );
    assert!(!removed.get());
    assert!(run(Some(1), true).is_err());
    changed.set(false);
    assert_eq!(run(None, false)?.status, "cancelled");
    assert_eq!(caches.replace(vec![719, 721]), [719, 721]);
    let done = run(None, true)?;
    assert_eq!(done.status, "pruned");
    assert!(!done.before.is_empty());
    assert!(done.after.is_some());
    assert_eq!(caches.take(), [719]);
    assert!(!removed.get());
    assert_eq!(run(Some(1), true)?.status, "removed");
    assert!(removed.get());
    assert!(run(Some(1), true).is_err());
    assert!(inspect(&|_| Err("offline".into())).is_err());
    Ok(())
}
#[test]
#[ignore = "explicit disposable offline container on the local engine"]
fn disposable_container() -> Result<()> {
    let dir = tempfile::tempdir()?;
    cli(&|| true, |q| {
        let created = q(&[
            "create",
            "--pull=never",
            "--network=none",
            "--read-only",
            "--tmpfs=/var/lib/postgresql/data",
            "--cap-drop=ALL",
            "--security-opt=no-new-privileges",
            "--entrypoint=/bin/sleep",
            "postgres:17-alpine3.22",
            "90",
        ])?;
        let id = created.trim();
        if id.len() != 64 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("invalid fixture identity".into());
        }
        let index = |list: &Inventory| {
            list.rows
                .iter()
                .position(|r| r.kind == "container" && r.id == id)
                .ok_or("missing fixture")
        };
        let run = || -> Result<()> {
            let before = inspect(q)?;
            let slot = Some(index(&before)?);
            assert_eq!(
                before.apply(dir.path(), slot, || true, |_| false)?,
                "cancelled"
            );
            q(&["start", id])?;
            let active = inspect(q)?;
            let pos = index(&active)?;
            assert_eq!(active.rows[pos].state, "running");
            assert!(
                active
                    .apply(dir.path(), Some(pos), || true, |_| panic!("protected"))
                    .is_err()
            );
            assert!(
                before
                    .apply(dir.path(), slot, || true, |prompt| prompt.contains(id))
                    .is_err()
            );
            assert_eq!(
                q(&["inspect", "--format", "{{.State.Running}}", id])?.trim(),
                "true"
            );
            q(&["stop", "-t", "1", id])?;
            let stopped = inspect(q)?;
            let pos = index(&stopped)?;
            assert_eq!(stopped.rows[pos].state, "exited");
            assert_eq!(
                stopped.apply(dir.path(), Some(pos), || true, |prompt| prompt.contains(id))?,
                "removed"
            );
            assert!(index(&inspect(q)?).is_err());
            let db = rusqlite::Connection::open(dir.path().join("witchup.db"))?;
            assert_eq!(db.query_row("SELECT count(*) FROM docker_actions WHERE kind='container' AND status='removed'",[],|r|r.get::<_,i64>(0))?,1);
            Ok(())
        };
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(run));
        if !matches!(outcome, Ok(Ok(()))) {
            let _ = q(&["stop", "-t", "1", id]);
            let _ = q(&["container", "rm", id]);
        }
        outcome.unwrap_or_else(|e| std::panic::resume_unwind(e))
    })
}
#[test]
fn locks_survive_restart_and_require_confirmation() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let item = Item {
        kind: "container",
        id: "a".repeat(64),
        name: "fixture".into(),
        size: "1 MB".into(),
        state: "exited".into(),
        eligible: true,
        protected: false,
        stamp: None,
    };
    let mut snap = Inventory {
        rows: vec![item],
        totals: vec![],
        engine: "fake".into(),
        at: Instant::now(),
    };
    snap.load_protection(dir.path())?;
    assert!(snap.rows[0].protected);
    assert_eq!(snap.protect(dir.path(), 0, false, |_| false)?, "cancelled");
    snap.load_protection(dir.path())?;
    assert!(snap.rows[0].protected);
    assert_eq!(snap.protect(dir.path(), 0, false, |_| true)?, "updated");
    snap.load_protection(dir.path())?;
    assert!(!snap.rows[0].protected);
    snap.engine = "second".into();
    snap.load_protection(dir.path())?;
    assert!(snap.rows[0].protected);
    assert!(snap.prune(dir.path(), 0, || true, |_| panic!()).is_err());
    Ok(())
}
