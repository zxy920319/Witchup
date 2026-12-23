use serde_json::Value;
use std::{env, fs, path::Path};
fn main() -> Result<(), String> {
    let a: Vec<_> = env::args().collect();
    if !(4..=5).contains(&a.len()) {
        return Err("worktree_preview REPO LOCAL_BRANCH ALLOWED_ROOT [PREVIOUS_JSON]".into());
    }
    let prior = if let Some(file) = a.get(4) {
        serde_json::from_slice(&fs::read(file).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?
    } else {
        Value::Null
    };
    println!(
        "{}",
        witchup_core::worktrees::preview(Path::new(&a[1]), &a[2], Path::new(&a[3]), prior)?
    );
    Ok(())
}
