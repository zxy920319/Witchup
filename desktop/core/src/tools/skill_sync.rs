//! Fixed bundled Skill sync. No shell, device session or arbitrary arguments.
use super::{
    bridge::CLIENT_SHA256,
    package::{Pins, profile},
    process::{Diagnostic, Run, environment},
};
use crate::Result;
use std::{path::Path, time::Duration};
pub fn uri_handler(
    status: impl Fn(&str) -> Result<&'static str>,
    register: bool,
    confirm: impl FnOnce(&str) -> bool,
    live: impl Fn() -> bool,
) -> Result<&'static str> {
    let home = profile()?;
    let image = crate::names::cli_image(&home);
    let mut pins = Pins::default();
    let _pin = pins.file(&image, CLIENT_SHA256)?;
    let path = image.to_str().ok_or("invalid path")?;
    let before = status(path)?;
    if before != "missing" || !register || !live() || !confirm(path) || !live() {
        return Ok(before);
    }
    let cwd = tempfile::tempdir()?;
    pins.dir(cwd.path())?;
    let result = Run {
        single_process: true,
        image: &image,
        cwd: cwd.path(),
        env: environment(&home)?,
        args: &["register-uri"],
        input: &[],
        timeout: Duration::from_secs(8),
    }
    .execute(|_| Ok(()), live)?;
    if result.code != 0 || result.diagnostics != 0 {
        return Err("registration unconfirmed".into());
    }
    status(path)
}
fn launch(home: &Path, live: impl Fn() -> bool) -> Result<&'static str> {
    let image = crate::names::cli_image(&profile()?);
    let mut pins = Pins::default();
    pins.file(&image, CLIENT_SHA256)?;
    let cwd = tempfile::tempdir()?;
    pins.dir(cwd.path())?;
    pins.dir(home)?;
    let mut env = environment(home)?;
    env.insert(
        "HOME".into(),
        home.to_str().ok_or("invalid profile")?.to_owned(),
    );
    let output = Run {
        single_process: true,
        image: &image,
        cwd: cwd.path(),
        env,
        args: &["skill", "sync"],
        input: &[],
        timeout: Duration::from_secs(25),
    }
    .execute(|_| Ok(()), live)?;
    if output.code == 0
        && output.diagnostics == 0
        && (output.stdout.ends_with(b"wumode sync complete\n")
            || output.stdout.ends_with(b"witchup sync complete\n"))
    {
        return Ok("verified");
    }
    if output.diagnostic == Diagnostic::SkillConflict {
        return Ok("conflict");
    }
    Err("unconfirmed sync".into())
}
pub fn apply(
    dir: &Path,
    confirm: impl FnOnce() -> bool,
    live: impl Fn() -> bool,
) -> Result<&'static str> {
    if !live() || !confirm() || !live() {
        return Ok("cancelled");
    }
    apply_to(dir, &profile()?, live)
}
fn apply_to(dir: &Path, home: &Path, live: impl Fn() -> bool) -> Result<&'static str> {
    let db = crate::store::control(dir)?;
    db.execute_batch("CREATE TABLE IF NOT EXISTS skill_sync_runs(at INTEGER NOT NULL,status TEXT NOT NULL); INSERT INTO skill_sync_runs VALUES(unixepoch(),'unconfirmed')")?;
    let id = db.last_insert_rowid();
    let result = launch(home, live)?;
    db.execute(
        "UPDATE skill_sync_runs SET status=? WHERE rowid=?",
        rusqlite::params![result, id],
    )?;
    Ok(result)
}
pub fn history(dir: &Path) -> Result<Vec<(i64, String)>> {
    let db = crate::store::control(dir)?;
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS skill_sync_runs(at INTEGER NOT NULL,status TEXT NOT NULL)",
    )?;
    Ok(db
        .prepare("SELECT at,status FROM skill_sync_runs ORDER BY rowid DESC LIMIT 10")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?)
}
#[test]
#[ignore = "explicit verified CLI with a disposable user profile only"]
fn temporary_skill_sync() -> Result<()> {
    let state = tempfile::tempdir()?;
    let tmp = tempfile::tempdir()?;
    let dir = state.path();
    let home = tmp.path();
    assert_ne!(home, profile()?);
    let file = home.join(r".agents\skills\wumode\SKILL.md");
    assert_eq!(apply(dir, || false, || true)?, "cancelled");
    assert!(history(dir)?.is_empty());
    assert_eq!(apply_to(dir, home, || true)?, "verified");
    let before = std::fs::read(&file)?;
    use sha2::{Digest, Sha256};
    assert_eq!(
        format!("{:x}", Sha256::digest(&before)),
        super::bridge::CLIENT_PINS.1
    );
    assert_eq!(
        uri_handler(|_| Ok("missing"), true, |_| false, || true)?,
        "missing"
    );
    assert_eq!(apply_to(dir, home, || true)?, "verified");
    assert_eq!(std::fs::read(&file)?, before);
    std::fs::write(&file, b"local edit")?;
    assert_eq!(apply_to(dir, home, || true)?, "conflict");
    assert_eq!(std::fs::read(&file)?, b"local edit");
    assert_eq!(history(dir)?.len(), 3);
    Ok(())
}
