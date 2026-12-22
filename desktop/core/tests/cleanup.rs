use sha2::{Digest, Sha256};
use std::fs;
use witchup_core::{Grant, Image, Result, cleanup::*, scan};
fn image() -> Image {
    let path = std::env::current_exe()
        .unwrap()
        .ancestors()
        .find(|p| p.ends_with("debug") || p.ends_with("release"))
        .unwrap()
        .join("WuMode-File-Worker.exe");
    let digest = Sha256::digest(fs::read(&path).expect("build witchup-file-worker first")).into();
    Image { path, digest }
}

use std::time::{Duration, SystemTime};
fn sample(path: &std::path::Path, days: u64) -> Result<()> {
    let mut f = fs::File::create(path)?;
    std::io::Write::write_all(&mut f, b"fixture")?;
    f.set_modified(SystemTime::now() - Duration::from_secs(days * 86400 + 30))?;
    Ok(())
}
#[test]
fn scoped_cleanup_reopens_and_never_replaces() -> Result<()> {
    let state = tempfile::tempdir()?;
    let dir = state.path();
    let temp = tempfile::tempdir()?;
    let original = temp.path().join("selected");
    fs::create_dir(&original)?;
    let root = original.as_path();
    let image = image();
    let protected = root.join("protected");
    fs::create_dir(&protected)?;
    let path = root.join("test file.tmp");
    sample(&path, 30)?;
    sample(&protected.join("child.tmp"), 31)?;
    let run = scan(
        dir,
        &image,
        &Grant::local(root, &[dir.into()], true)?,
        |_| {},
    )?;
    add(dir, root, "allow")?;
    add(dir, &protected, "protect")?;
    assert!(add(dir, &protected, "allow").is_err());
    let rule = records(dir)?
        .rules
        .into_iter()
        .find(|r| r.kind == "protect")
        .unwrap();
    remove(dir, rule.id)?;
    assert_eq!(records(dir)?.rules.len(), 1);
    add(dir, &protected, "protect")?;
    assert!(remove(dir, rule.id).is_err());
    let preview = Preview::inspect(dir, root, run.id)?;
    assert_eq!(preview.rows.len(), 1);
    let row = &preview.rows[0];
    assert_eq!(row.kind, "low");
    preview.cancel(dir, row)?;
    let locked = fs::File::open(&path)?;
    assert!(preview.apply(dir, &image, row).is_err());
    drop(locked);
    let history = serde_json::to_value(records(dir)?.audit)?;
    assert_eq!(history[0]["outcome"], "failed");
    assert_eq!(history[1]["outcome"], "cancelled");
    let id = preview.apply(dir, &image, row)?;
    assert!(!path.exists());
    let history = serde_json::to_value(records(dir)?.audit)?;
    assert!(!history.to_string().contains("test file.tmp"));
    for (i, outcome) in ["verified", "failed", "cancelled"].iter().enumerate() {
        assert_eq!(history[i]["outcome"], *outcome);
        assert_eq!(history[i]["action"], "hold");
        assert_eq!(history[i]["object"], format!("{}-{}", run.id, row.entry));
        assert!(history[i]["at"].as_i64().unwrap() > 0);
        if i > 0 {
            assert!(history[i - 1]["at"].as_i64() >= history[i]["at"].as_i64());
            assert!(history[i - 1]["id"].as_i64() > history[i]["id"].as_i64());
        }
    }
    drop(preview);
    assert_eq!(records(dir)?.holds[0].phase, "held");
    assert!(present(dir, root, id)?);
    assert!(present(dir, &protected, id).is_err());
    let absent = temp.path().join("detached");
    fs::rename(root, &absent)?;
    witchup_core::recover(dir)?;
    assert!(present(dir, root, id).is_err());
    assert_eq!(records(dir)?.holds[0].id, id);
    fs::create_dir(root)?;
    assert!(present(dir, root, id).is_err());
    assert_eq!(records(dir)?.holds[0].phase, "held");
    fs::remove_dir(root)?;
    fs::rename(&absent, root)?;
    assert!(present(dir, root, id)?);
    let folder = root.join(".witchup-vault-hold");
    let staged = root.join("offline");
    fs::rename(&folder, &staged)?;
    assert!(!present(dir, root, id)?);
    fs::rename(&staged, &folder)?;
    fs::write(&path, b"conflict")?;
    assert!(restore(dir, root, id, &image).is_err());
    assert_eq!(fs::read(&path)?, b"conflict");
    fs::remove_file(&path)?;
    restore(dir, root, id, &image)?;
    assert_eq!(fs::read(&path)?, b"fixture");
    assert!(records(dir)?.holds.is_empty());
    assert!(restore(dir, root, id, &image).is_err());
    let p = Preview::inspect(dir, root, run.id)?;
    add(dir, root, "exclude")?;
    assert!(p.apply(dir, &image, &p.rows[0]).is_err());
    assert!(Preview::inspect(dir, root, run.id)?.rows.is_empty());
    Ok(())
}
#[test]
fn candidate_thresholds_and_tamper() -> Result<()> {
    let state = tempfile::tempdir()?;
    let dir = state.path();
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    let image = image();
    for ext in [
        "tmp",
        "dmp",
        "log",
        "crdownload",
        "part",
        "incomplete",
        "pyc",
        "db",
        "txt",
    ] {
        for days in [13, 14, 29, 30, 31] {
            sample(&root.join(format!("{days}.{ext}")), days)?
        }
    }
    add(dir, root, "allow")?;
    let run = scan(
        dir,
        &image,
        &Grant::local(root, &[dir.into()], true)?,
        |_| {},
    )?;
    let preview = Preview::inspect(dir, root, run.id)?;
    let mut recent = preview
        .rows
        .iter()
        .filter(|row| row.kind == "recent")
        .map(|row| row.relative.as_str())
        .collect::<Vec<_>>();
    recent.sort_unstable();
    assert_eq!(recent, ["13.log", "13.pyc", "13.tmp"]);
    assert_eq!(preview.rows.len() - recent.len(), 28);
    for row in preview.rows.iter().filter(|row| row.kind == "recent") {
        assert!(preview.selected_files(&[row.entry], true).is_none());
    }
    assert_eq!(preview.rows.iter().filter(|r| r.kind == "low").count(), 2);
    let row = &preview.rows[0];
    let path = root.join(&row.relative);
    let modified = path.metadata()?.modified()?;
    fs::write(&path, b"changed")?;
    fs::File::options()
        .write(true)
        .open(&path)?
        .set_modified(modified)?;
    assert!(preview.apply(dir, &image, row).is_err());
    let id = preview.apply(dir, &image, &preview.rows[1])?;
    let held = fs::read_dir(root.join(".witchup-vault-hold"))?
        .next()
        .unwrap()?
        .path();
    fs::write(&held, b"changed")?;
    assert!(restore(dir, root, id, &image).is_err());
    assert!(held.exists());
    Ok(())
}
#[test]
fn disposal_requires_current_manifest_and_explicit_selection() -> Result<()> {
    let state = tempfile::tempdir()?;
    let dir = state.path();
    let data = tempfile::tempdir()?;
    let root = data.path();
    let image = image();
    for name in [
        "selected.tmp",
        "keep.tmp",
        "old.log",
        "expired.tmp",
        "stream.tmp",
        "changed.tmp",
        "late.tmp",
        "race.tmp",
    ] {
        sample(&root.join(name), 31)?;
    }
    add(dir, root, "allow")?;
    let run = scan(
        dir,
        &image,
        &Grant::local(root, &[dir.into()], true)?,
        |_| {},
    )?;
    let p = Preview::inspect(dir, root, run.id)?;
    let hold = |name: &str| {
        p.apply(
            dir,
            &image,
            p.rows.iter().find(|r| r.relative == name).unwrap(),
        )
    };
    let review = |id, mode| Disposal::review(dir, root, id, mode);
    let id = hold("selected.tmp")?;
    review(id, Mode::LowRisk)?.cancel()?;
    assert!(present(dir, root, id)?);
    let git_guard = review(id, Mode::LowRisk)?;
    fs::write(root.join(".git"), b"synthetic worktree marker")?;
    assert!(git_guard.confirmed(&image, || true).is_err());
    assert!(present(dir, root, id)?);
    fs::remove_file(root.join(".git"))?;
    let stale = review(id, Mode::LowRisk)?;
    add(dir, root, "protect")?;
    assert!(stale.confirmed(&image, || true).is_err());
    assert!(review(id, Mode::Held)?.confirmed(&image, || true).is_err());
    remove(dir, records(dir)?.rules[0].id)?;
    add(dir, root, "allow")?;
    assert!(
        review(id, Mode::LowRisk)?
            .confirmed(&image, || false)
            .is_err()
    );
    assert!(present(dir, root, id)?);
    review(id, Mode::LowRisk)?.confirmed(&image, || true)?;
    assert!(!root.join("selected.tmp").exists());
    assert_eq!(fs::read(root.join("keep.tmp"))?, b"fixture");
    assert!(review(id, Mode::Held).is_err());
    assert!(records(dir)?.holds.is_empty());
    assert_eq!(fs::read_dir(root.join(".witchup-vault-hold"))?.count(), 0);
    let p = Preview::inspect(dir, root, run.id)?;
    let hold = |name: &str| {
        p.apply(
            dir,
            &image,
            p.rows.iter().find(|r| r.relative == name).unwrap(),
        )
    };
    let c = rusqlite::Connection::open(dir.join("witchup.db"))?;
    let held_path = |id: i64| -> Result<std::path::PathBuf> {
        let token: String = c.query_row("SELECT token FROM local_holds WHERE id=?", [id], |r| {
            r.get(0)
        })?;
        Ok(root
            .join(".witchup-vault-hold")
            .join(format!("{token}.hold")))
    };
    let log = hold("old.log")?;
    assert!(
        review(log, Mode::LowRisk)?
            .confirmed(&image, || true)
            .is_err()
    );
    c.execute(
        "UPDATE local_holds SET at=unixepoch()-29*86400 WHERE id=?",
        [log],
    )?;
    assert!(review(log, Mode::Expired).is_err());
    c.execute(
        "UPDATE local_holds SET at=unixepoch()-30*86400 WHERE id=?",
        [log],
    )?;
    let lock = fs::File::open(held_path(log)?)?;
    assert!(
        review(log, Mode::Expired)?
            .confirmed(&image, || true)
            .is_err()
    );
    drop(lock);
    review(log, Mode::Expired)?.confirmed(&image, || true)?;
    let expired = hold("expired.tmp")?;
    c.execute(
        "UPDATE local_holds SET at=unixepoch()-31*86400 WHERE id=?",
        [expired],
    )?;
    let file = held_path(expired)?;
    let modified = file.metadata()?.modified()?;
    review(expired, Mode::Expired)?.cancel()?;
    assert_eq!(fs::read(&file)?, b"fixture");
    let ticket = review(expired, Mode::Expired)?;
    let replace = |value: &[u8]| -> Result<()> {
        fs::write(&file, value)?;
        fs::File::options()
            .write(true)
            .open(&file)?
            .set_modified(modified)?;
        Ok(())
    };
    replace(b"changed")?;
    assert!(ticket.confirmed(&image, || true).is_err());
    assert_eq!(fs::read(&file)?, b"changed");
    replace(b"fixture")?;
    review(expired, Mode::Expired)?.confirmed(&image, || true)?;
    assert!(!file.exists());
    assert_eq!(fs::read(root.join("keep.tmp"))?, b"fixture");
    let stream = hold("stream.tmp")?;
    let file = held_path(stream)?;
    fs::write(format!("{}:extra", file.display()), b"retained")?;
    assert!(
        review(stream, Mode::Held)?
            .confirmed(&image, || true)
            .is_err()
    );
    assert!(file.exists());
    let changed = hold("changed.tmp")?;
    let file = held_path(changed)?;
    let ticket = review(changed, Mode::Held)?;
    let modified = file.metadata()?.modified()?;
    fs::write(&file, b"changed")?;
    fs::File::options()
        .write(true)
        .open(&file)?
        .set_modified(modified)?;
    assert!(ticket.confirmed(&image, || true).is_err());
    assert_eq!(fs::read(file)?, b"changed");
    let race = hold("race.tmp")?;
    let counter = std::cell::Cell::new(0);
    let source = root.join("race.tmp");
    let result = review(race, Mode::Held)?.confirmed(&image, || {
        counter.set(counter.get() + 1);
        if counter.get() == 3 {
            fs::write(&source, b"new").unwrap();
        }
        true
    });
    assert!(result.is_err());
    assert_eq!(fs::read(&source)?, b"new");
    fs::rename(&source, root.join("preserved.tmp"))?;
    restore(dir, root, race, &image)?;
    assert_eq!(fs::read(source)?, b"fixture");
    let late = hold("late.tmp")?;
    let counter = std::cell::Cell::new(0);
    assert!(
        review(late, Mode::Held)?
            .confirmed(&image, || {
                counter.set(counter.get() + 1);
                counter.get() < 3
            })
            .is_err()
    );
    assert!(review(late, Mode::Held).is_err());
    restore(dir, root, late, &image)?;
    assert_eq!(fs::read(root.join("late.tmp"))?, b"fixture");
    Ok(())
}
#[test]
fn parity_hold_lifecycle() -> Result<()> {
    let state = tempfile::tempdir()?;
    let data = tempfile::tempdir()?;
    let dir = state.path();
    let root = data.path();
    let image = image();
    for name in ["busy", "restore", "tamper", "purge"] {
        sample(&root.join(format!("{name}.tmp")), 31)?;
    }
    add(dir, root, "allow")?;
    let run = scan(
        dir,
        &image,
        &Grant::local(root, &[dir.into()], true)?,
        |_| {},
    )?;
    let p = Preview::inspect(dir, root, run.id)?;
    assert_eq!(p.rows.len(), 4);
    let hold = |name: &str| {
        p.apply(
            dir,
            &image,
            p.rows.iter().find(|r| r.relative == name).unwrap(),
        )
    };
    let busy = fs::File::open(root.join("busy.tmp"))?;
    p.cancel(dir, &p.rows[0])?;
    assert!(hold("busy.tmp").is_err());
    let good = hold("restore.tmp")?;
    drop(busy);
    assert_eq!(fs::read(root.join("busy.tmp"))?, b"fixture");
    let conflict = root.join("restore.tmp");
    fs::write(&conflict, b"conflict")?;
    assert!(restore(dir, root, good, &image).is_err());
    assert_eq!(fs::read(&conflict)?, b"conflict");
    fs::rename(&conflict, root.join("user-copy"))?;
    restore(dir, root, good, &image)?;
    assert_eq!(fs::read(conflict)?, b"fixture");
    let bad = hold("tamper.tmp")?;
    let folder = root.join(".witchup-vault-hold");
    let held = fs::read_dir(&folder)?.next().unwrap()?.path();
    let stamp = held.metadata()?.modified()?;
    fs::write(&held, b"changed")?;
    fs::File::options()
        .write(true)
        .open(&held)?
        .set_modified(stamp)?;
    assert!(restore(dir, root, bad, &image).is_err());
    assert!(
        Disposal::review(dir, root, bad, Mode::Held)?
            .confirmed(&image, || true)
            .is_err()
    );
    assert_eq!(fs::read(&held)?, b"changed");
    let remove = hold("purge.tmp")?;
    Disposal::review(dir, root, remove, Mode::Held)?.confirmed(&image, || true)?;
    assert_eq!(records(dir)?.holds.len(), 1);
    assert_eq!(records(dir)?.holds[0].id, bad);
    let audits = serde_json::to_value(records(dir)?.audit)?;
    let mut previous = i64::MAX;
    let mut outcomes = std::collections::BTreeSet::new();
    for a in audits.as_array().unwrap() {
        let id = a["id"].as_i64().unwrap();
        assert!(id < previous);
        previous = id;
        assert_eq!(serde_json::to_value(operation(dir, id)?.audit)?, *a);
        assert!(!a.to_string().contains(".tmp"));
        outcomes.insert(a["outcome"].as_str().unwrap());
    }
    assert_eq!(
        outcomes,
        std::collections::BTreeSet::from(["cancelled", "failed", "verified"])
    );
    Ok(())
}

#[test]
fn preview_rejects_replaced_parent_even_if_target_is_the_same_file() -> Result<()> {
    let state = tempfile::tempdir()?;
    let dir = state.path();
    let data = tempfile::tempdir()?;
    let root = data.path();
    let image = image();
    let child = root.join("child");
    let path = child.join("30.tmp");
    fs::create_dir(&child)?;
    sample(&path, 30)?;
    add(dir, root, "allow")?;
    let run = scan(
        dir,
        &image,
        &Grant::local(root, &[dir.into()], true)?,
        |_| {},
    )?;
    let preview = Preview::inspect(dir, root, run.id)?;
    assert_eq!(preview.rows.len(), 1);
    let id = fs::metadata(&path)?.modified()?;
    fs::rename(&child, root.join("moved"))?;
    let status = std::process::Command::new("cmd.exe")
        .current_dir(root)
        .args(["/d", "/c", "mklink", "/J", "child", "moved"])
        .output()?
        .status;
    assert!(status.success());
    assert_eq!(fs::metadata(&path)?.modified()?, id);
    assert!(preview.apply(dir, &image, &preview.rows[0]).is_err());
    assert_eq!(fs::read(root.join("moved/30.tmp"))?, b"fixture");
    assert!(records(dir)?.holds.is_empty());
    Ok(())
}
