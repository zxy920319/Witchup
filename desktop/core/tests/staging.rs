//! Lose the host process after the first durable receipt, without Rust drops.
//! Parent owns both disposable trees. No path is recovered from the queue.
use std::{fs, path::Path, process::Command, sync::atomic::AtomicBool};
use witchup_core::{
    Result, recover,
    transfer::{CopyPreview, CopyRoots},
};

fn inspect(a: &Path, b: &Path, stop: &AtomicBool) -> Result<CopyPreview> {
    CopyPreview::inspect(
        CopyRoots::select(&a.join("cache"), &b.join("stage"), &[])?,
        stop,
    )
}

#[test]
#[ignore = "sacrificial helper for host_loss"]
fn interrupted_host() -> Result<()> {
    let a = std::env::current_dir()?;
    let b = std::env::var_os("WITCHUP_TEST_STAGING").ok_or("missing fixture")?;
    let stop = AtomicBool::new(false);
    inspect(&a, Path::new(&b), &stop)?.stage(&a, &stop, |_| std::process::exit(42))?;
    Err("did not interrupt".into())
}

#[test]
fn host_loss() -> Result<()> {
    let a = tempfile::tempdir()?;
    let b = tempfile::tempdir_in(
        std::env::var_os("WITCHUP_TEST_SECOND_VOLUME")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target"))
            .canonicalize()?,
    )?;
    let (a, b) = (a.path(), b.path());
    fs::create_dir(a.join("cache"))?;
    fs::create_dir(b.join("stage"))?;
    for name in ["first", "second"] {
        fs::write(a.join("cache").join(name), name)?;
    }
    let status = Command::new(std::env::current_exe()?)
        .args(["--ignored", "--exact", "interrupted_host"])
        .current_dir(a)
        .env_clear()
        .env(
            "SystemRoot",
            std::env::var_os("SystemRoot").ok_or("system")?,
        )
        .env("WITCHUP_TEST_STAGING", b)
        .status()?;
    assert_eq!(status.code(), Some(42));
    recover(a)?;
    assert_eq!(fs::read(b.join("stage/first"))?, b"first");
    assert!(!b.join("stage/second").exists());
    let stop = AtomicBool::new(false);
    let r = inspect(a, b, &stop)?.stage(a, &stop, |_| {})?;
    assert_eq!((r.rechecked, r.copied), (1, 1));
    for name in ["first", "second"] {
        assert_eq!(fs::read(a.join("cache").join(name))?, name.as_bytes());
        assert_eq!(fs::read(b.join("stage").join(name))?, name.as_bytes());
    }
    Ok(())
}
