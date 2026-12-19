use sha2::{Digest, Sha256};
use std::fs;
use witchup_core::{Grant, Image, Result, cleanup::*, scan};
fn image() -> Image {
    let path = std::env::current_exe()
        .unwrap()
        .ancestors()
        .find(|p| p.ends_with("debug") || p.ends_with("release"))
        .unwrap()
        .join("witchup-file-worker.exe");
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
    let root = temp.path();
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
    drop(preview);
    assert_eq!(records(dir)?.holds[0].phase, "held");
    assert!(present(dir, root, id)?);
    assert!(present(dir, &protected, id).is_err());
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
    assert_eq!(preview.rows.len(), 28);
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
