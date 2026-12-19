//! T-V37 parity probe. Generated samples only.
use sha2::{Digest, Sha256};
use witchup_core::{Grant, Image, Result, model_page, scan};
fn main() -> Result<()> {
    let root = std::env::current_dir()?;
    if !root
        .file_name()
        .is_some_and(|s| s.to_string_lossy().starts_with("v37-new-"))
    {
        return Err("fixture required".into());
    }
    let path = std::env::current_exe()?
        .parent()
        .and_then(|p| p.parent())
        .ok_or("worker")?
        .join("witchup-file-worker.exe");
    let digest = Sha256::digest(std::fs::read(&path)?).into();
    let state = tempfile::tempdir()?;
    let scan = scan(
        state.path(),
        &Image { path, digest },
        &Grant::local(&root, &[], false)?,
        |_| {},
    )?;
    if scan.files != 16 || scan.errors + scan.offline + scan.links != 0 {
        return Err("incomplete".into());
    }
    let rows = model_page(state.path(), scan.id, "", 0)?
        .into_iter()
        .map(|r| {
            (
                r.path,
                r.bytes,
                r.precision.unwrap_or_else(|| "未知".into()),
            )
        })
        .collect::<Vec<_>>();
    println!("{}", serde_json::to_string(&rows)?);
    Ok(())
}
