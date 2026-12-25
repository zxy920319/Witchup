//! A sacrificial LPAC child returns one good frame, then dies mid-frame.
use sha2::{Digest, Sha256};
use std::{fs, path::Path};
#[path = "support/truncated.rs"]
mod truncated;
use wumode_core::{Grant, Image, Result, history, page, recover, scan};
fn image(path: &Path) -> Result<Image> {
    Ok(Image {
        path: path.to_owned(),
        digest: Sha256::digest(fs::read(path)?).into(),
    })
}
fn main() -> Result<()> {
    if wumode_core::names::env_var_os("WUMODE_ISOLATED", "WITCHUP_ISOLATED").is_some() {
        return truncated::broken_worker();
    }
    let exe = std::env::current_exe()?;
    let real = image(
        &exe.ancestors()
            .find(|p| p.ends_with("debug") || p.ends_with("release"))
            .unwrap()
            .join("WuMode-File-Worker.exe"),
    )?;
    let dir = tempfile::tempdir()?;
    let root = tempfile::tempdir()?;
    let state = dir.path();
    recover(state)?;
    let grant = || Grant::local(root.path(), &[], false);
    fs::write(root.path().join("original"), b"data")?;
    let original = scan(state, &real, &grant()?, |_| {})?;
    fs::write(root.path().join("new"), b"data")?;
    let mut observed = 0;
    assert!(scan(state, &image(&exe)?, &grant()?, |s| observed = s.files).is_err());
    assert_eq!(observed, 1);
    assert_eq!(history(state)?[0].status, "interrupted");
    assert_eq!(page(state, original.id, "", 0)?.len(), 1);
    let db = rusqlite::Connection::open(state.join("inventory.db"))?;
    assert_eq!(
        db.query_row("SELECT count(*) FROM entries", [], |row| row
            .get::<_, usize>(0))?,
        1
    );
    assert_eq!(scan(state, &real, &grant()?, |_| {})?.files, 2);
    println!("PASS truncated worker output rolled back, history retained, rescan clean");
    Ok(())
}
