//! Driven only by validation/migration.py in disposable directories.
use std::{cell::Cell, fs};
use witchup_core::{
    Result,
    migration::{Freeze, Kind, Stage},
};
fn main() -> Result<()> {
    let dir = std::env::current_dir()?;
    if fs::read(dir.join("synthetic-only"))? != b"migration fixture v1" {
        return Err("use the synthetic driver".into());
    }
    let mut freeze = Freeze::default();
    use std::os::windows::fs::OpenOptionsExt;
    let mut decoys = Vec::new();
    for path in [
        "endpoint.json",
        ".codex/sessions/marker.json",
        ".dsh/marker.json",
        ".mcp.json",
        "credentials.json",
    ] {
        decoys.push(
            fs::File::options()
                .read(true)
                .share_mode(0)
                .open(dir.join(path))?,
        );
    }
    let mut stage = Stage::create()?;
    assert_eq!(stage.count()?, 0);
    let key = "a".repeat(64);
    let journal = format!("review-{key}.dpapi");
    let mut witness = None;
    for pass in 0..3 {
        for (n, (name, kind, total, pending)) in [
            ("timeline.sqlite", Kind::Timeline, 2, 0),
            ("actions.db", Kind::Actions, 13, 1),
            ("public/executions.sqlite", Kind::Public, 2, 2),
            ("internal/executions.sqlite", Kind::Internal, 2, 2),
            ("activity.sqlite", Kind::Activity, 2, 1),
            ("settings.json", Kind::Settings, 1, 0),
            ("known_runtime.json", Kind::KnownRuntime, 1, 0),
            ("scopes.json", Kind::Scopes, 1, 1),
            ("bench.json", Kind::Bench, 2, 0),
            ("worktree-inventory-v1.json", Kind::Trees, 1, 0),
            ("jobs.json", Kind::Jobs, 3, 1),
            ("public/installation.json", Kind::Installation, 1, 1),
            ("public/providers.json", Kind::Provider, 1, 1),
            ("public/win32-x64.json", Kind::Manifest, 1, 0),
            ("public/job.json", Kind::Development, 1, 1),
            ("public/home.json", Kind::Home, 1, 1),
            ("internal/installation.json", Kind::Installation, 1, 1),
            ("internal/providers.json", Kind::Provider, 1, 1),
            ("internal/win32-x64.json", Kind::Manifest, 1, 0),
            ("internal/job.json", Kind::Development, 1, 1),
            ("internal/home.json", Kind::Home, 1, 1),
            (journal.as_str(), Kind::Review, 1, 1),
            ("public/reviews.sqlite", Kind::PublicReviews, 3, 2),
            ("internal/reviews.sqlite", Kind::InternalReviews, 3, 2),
        ]
        .into_iter()
        .enumerate()
        {
            let src = dir.join(name);
            let origin = [(n + 1) as u8; 16];
            if pass == 0 {
                let before = stage.count()?;
                let count = Cell::new(0);
                assert!(
                    stage
                        .import(&mut freeze, &src, origin, kind, || {
                            count.set(count.get() + 1);
                            count.get() <= 2
                        })
                        .is_err()
                );
                assert_eq!(stage.count()?, before);
            }
            let c = stage.import(&mut freeze, &src, origin, kind, || true)?;
            assert!(c.balanced());
            assert_eq!(c.source, total);
            assert_eq!(c.failed, 0);
            if pass == 0 {
                assert_eq!(
                    (c.imported, c.pending, c.duplicate),
                    (total - pending, pending, 0)
                )
            } else {
                assert_eq!((c.imported, c.pending, c.duplicate), (0, 0, total))
            }
        }
        assert_eq!((stage.count()?, stage.pending()?), (47, 21));
        let manifest = stage.manifest()?;
        let report = stage.reconcile(&manifest, || true)?;
        assert_eq!(
            (report.records, report.archived, report.pending),
            (47, 26, 21)
        );
        assert_eq!(report.reasons["pending_ack"], 2);
        assert_eq!(report.reasons["unknown_review"], 2);
        assert_eq!(report.reasons["unknown_execution"], 2);
        assert_eq!(report.reasons["revoked_event"], 1);
        assert_eq!(report.reasons.len(), 13);
        assert!(stage.reconcile(&manifest, || false).is_err());
        if pass == 0 {
            println!("pending review by reason {:?}", report.reasons);
            println!(
                "verified archive by domain (archived, pending) {:?}",
                manifest.counts
            );
            witness = Some(manifest)
        } else {
            assert_eq!(Some(&manifest), witness.as_ref())
        }
        stage = stage.rehearse_reopen(witness.as_ref().unwrap(), || true)?;
        assert_eq!(stage.manifest()?, *witness.as_ref().unwrap());
        assert_eq!(stage.reconcile(witness.as_ref().unwrap(), || true)?, report);
        println!("disk backup closed, reopened read-only, restored and compared");
        println!("stage pass {pass}: 47 rows, 21 unresolved, switch disabled");
    }
    let sealed = stage.archived([22; 16], "D12", &key)?.unwrap();
    assert!(sealed == fs::read(dir.join(&journal))?);
    let backup = dir.join("rollback");
    fs::create_dir(&backup)?;
    let mismatched = backup.join(format!("review-{}.dpapi", "b".repeat(64)));
    fs::write(&mismatched, &sealed)?;
    let mut broken = sealed.clone();
    *broken.last_mut().unwrap() ^= 1;
    let copy = backup.join(&journal);
    fs::write(&copy, &broken)?;
    let mut rejected = Stage::create()?;
    for path in [&mismatched, &copy] {
        assert!(
            rejected
                .import(&mut freeze, path, [22; 16], Kind::Review, || true)
                .is_err()
        );
        assert_eq!(rejected.count()?, 0);
    }
    fs::write(&copy, &sealed)?;
    println!("PASS D12 encrypted bytes preserved, mismatch and damage frozen");
    for (first, variant, provider) in [(12, "public", "openai"), (17, "internal", "ollama")] {
        for (i, d) in ["D13", "D16", "D17", "D19", "D21"].into_iter().enumerate() {
            let raw = stage
                .archived([first + i as u8; 16], d, "reference")?
                .unwrap();
            let text = std::str::from_utf8(&raw)?;
            for bad in [
                "excluded-marker",
                "absent.py",
                "http:",
                "https:",
                "synthetic",
                "prompt",
                "historyProviderPath",
            ] {
                assert!(!text.contains(bad));
            }
            let v = serde_json::from_slice::<serde_json::Value>(&raw)?;
            assert_eq!(v["enabled"], false);
            match d {
                "D16" => {
                    assert_eq!(v["provider"], provider);
                    assert_eq!(v["model"], "fixture");
                    assert_eq!(v["purpose"], "review");
                }
                "D17" => assert!(v["entries"].as_u64().unwrap() > 0),
                "D19" => assert_eq!(
                    v["repository"],
                    dir.join(variant).join("same-repo").to_str().unwrap()
                ),
                "D21" => assert_eq!(v["previous"], true),
                _ => {}
            }
        }
    }
    freeze.snapshot(&dir.join("alias.sqlite"), [1; 16])?;
    assert_eq!(freeze.alias_count(), 8);
    assert!(
        freeze
            .snapshot(&dir.join("timeline.sqlite"), [9; 16])
            .is_err()
    );
    assert_eq!(freeze.physical_count(), 7);
    for (origin, variant) in [([23; 16], "public"), ([24; 16], "internal")] {
        for (id, status) in [
            ("delivered", "delivered"),
            ("unknown", "unknown"),
            ("pending", "pending_ack"),
        ] {
            assert_eq!(
                stage.archived(origin, "D18", id)?.unwrap(),
                serde_json::to_vec(&(variant, "v1", status))?
            );
        }
    }
    let config = stage.archived([6; 16], "D01", "paths")?.unwrap();
    let cfg = serde_json::from_slice::<serde_json::Value>(&config)?;
    assert!(cfg.get("backend").is_none() && cfg.get("online").is_none());
    assert!(
        stage
            .archived([7; 16], "D05", "fixture-runtime")?
            .unwrap()
            .is_empty()
    );
    let project = stage.archived([8; 16], "D11", "fixture")?.unwrap();
    let scoped = serde_json::from_slice::<serde_json::Value>(&project)?;
    assert_eq!(scoped["version"], 2);
    assert_eq!(scoped["archived"], true);
    let project_dir = dir.parent().unwrap().join(format!(
        "{} 测试 project",
        dir.file_name().unwrap().to_str().unwrap()
    ));
    assert!(project_dir.is_dir());
    let activity = freeze.snapshot(&dir.join("activity.sqlite"), [5; 16])?;
    for (state, sent) in [("requested", 1), ("revoked", 0)] {
        let key: String =
            activity.query_row("SELECT event FROM events WHERE state=?", [state], |r| {
                r.get(0)
            })?;
        let e = stage.archived([5; 16], "D14", &key)?.unwrap();
        let fields = serde_json::from_slice::<serde_json::Value>(&e)?;
        assert_eq!(fields[6], state);
        assert_eq!(fields[8], sent);
    }
    for (id, expected) in [("1", 21), ("2", 34)] {
        use std::io::Read;
        let payload = stage.archived([1; 16], "D02", id)?.unwrap();
        let sep = payload.iter().position(|v| *v == 0).unwrap();
        let mut raw = Vec::new();
        flate2::read::ZlibDecoder::new(&payload[sep + 1..]).read_to_end(&mut raw)?;
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&raw)?["folder"],
            expected
        );
    }
    assert_eq!(
        stage.archived([2; 16], "D03", "wal-only")?.unwrap(),
        b"exclude"
    );
    assert!(stage.archived([2; 16], "D03", "armed")?.is_none());
    for (domain, k) in [
        ("D07", "armed"),
        ("D07", "auto_sessions"),
        ("D09", "daily"),
        ("D09", "expiry"),
        ("D09", "startup"),
    ] {
        let b = stage.archived([2; 16], domain, k)?.unwrap();
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&b)?,
            serde_json::json!({"previous":true,"enabled":false})
        );
    }
    for variant in ["a", "b"] {
        let location = project_dir.join(variant).join("same.safetensors");
        assert_eq!(
            stage
                .archived([9; 16], "D06", location.to_str().unwrap())?
                .unwrap(),
            format!("{variant} 2s").as_bytes()
        );
    }
    assert_eq!(
        stage
            .archived(
                [10; 16],
                "D07",
                project_dir
                    .join("work")
                    .components()
                    .collect::<std::path::PathBuf>()
                    .to_str()
                    .unwrap()
            )?
            .unwrap(),
        b"[1,20,7]"
    );
    for (k, state) in [
        ("running", "unknown"),
        ("cancelled", "cancelled"),
        ("done", "done"),
    ] {
        let b = stage.archived([11; 16], "D10", k)?.unwrap();
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&b)?,
            serde_json::json!(["full", k, state])
        );
    }
    for (origin, variant) in [([3; 16], "public"), ([4; 16], "internal")] {
        assert_eq!(
            stage.archived(origin, "D20", "same-id")?.unwrap(),
            b"close_unconfirmed"
        );
        let payload = stage.archived(origin, "D18", "same-id")?.unwrap();
        assert!(!payload.windows(15).any(|s| s == b"excluded-marker"));
        let fields = serde_json::from_slice::<serde_json::Value>(&payload)?;
        assert_eq!(fields[0], variant);
        assert_eq!(fields[4], "active");
    }
    let tmp = tempfile::tempdir()?;
    let path = tmp.path().join("conflict.sqlite");
    let db = rusqlite::Connection::open(&path)?;
    db.execute_batch(
        "CREATE TABLE rules(path TEXT PRIMARY KEY,rule TEXT);
    CREATE TABLE prefs(k TEXT PRIMARY KEY,v TEXT);
    CREATE TABLE vault(id,t,path,location,bytes,allocated,hash,state,kind,source);
    INSERT INTO rules VALUES('new','exclude'),('wal-only','allow')",
    )?;
    drop(db);
    let conflict = stage.import(
        &mut Freeze::default(),
        &path,
        [2; 16],
        Kind::Actions,
        || true,
    )?;
    assert_eq!(
        (conflict.source, conflict.failed, stage.count()?),
        (2, 2, 47)
    );
    assert!(stage.archived([2; 16], "D03", "new")?.is_none());
    assert_eq!(
        stage.archived([2; 16], "D03", "wal-only")?.unwrap(),
        b"exclude"
    );
    use witchup_core::migration::{HoldStatus::*, inspect_hold};
    let source = stage.archived([2; 16], "D04", "a")?.unwrap();
    let fields = serde_json::from_slice::<serde_json::Value>(&source)?;
    assert_eq!(fields[1], "restore");
    assert_eq!(fields[2], "item");
    let size = fields[3].as_u64().unwrap();
    assert!(fields[4].is_null());
    let digest = fields[5].as_str().unwrap();
    let hold = dir.join(".witchup-vault-hold");
    assert_eq!(inspect_hold(&hold, "item", size, digest)?, Verified);
    assert_eq!(inspect_hold(&hold, "../item", size, digest)?, Unsafe);
    assert_eq!(inspect_hold(&hold, "absent", size, digest)?, Missing);
    assert_eq!(
        inspect_hold(&tmp.path().join("offline"), "item", size, digest)?,
        Offline
    );
    // Rehearse restoration only in a second, disposable copy. No overwrite.
    let original = tmp.path().join("restore");
    let item = tmp.path().join("item");
    fs::copy(hold.join("item"), &item)?;
    fs::write(&original, b"existing")?;
    let restore = || -> Result<()> {
        if inspect_hold(tmp.path(), "item", size, digest)? != Verified {
            return Err("retain".into());
        }
        let mut dest = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&original)?;
        std::io::copy(&mut fs::File::open(&item)?, &mut dest)?;
        dest.sync_all()?;
        drop(dest);
        assert_eq!(inspect_hold(tmp.path(), "restore", size, digest)?, Verified);
        Ok(())
    };
    assert!(restore().is_err());
    assert_eq!(fs::read(&original)?, b"existing");
    fs::rename(&original, tmp.path().join("collision-preserved"))?;
    restore()?;
    fs::write(&item, b"changed")?;
    assert_eq!(inspect_hold(tmp.path(), "item", size, digest)?, Changed);
    assert_eq!(fs::read(hold.join("item"))?, b"fixture");
    drop(stage);
    assert_eq!(Stage::create()?.count()?, 0);
    println!(
        "PASS 7 physical snapshots, 16 JSON documents, D18 review states, D20 pending close, cancelled batches rolled back, original hold in place"
    );
    Ok(())
}
