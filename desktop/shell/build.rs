use sha2::{Digest, Sha256};
use std::{env, fs, path::PathBuf};
fn main() {
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target")
        .join(env::var("PROFILE").unwrap())
        .join("witchup-file-worker.exe");
    println!("cargo:rerun-if-changed={}", path.display());
    let hash = fs::read(path)
        .ok()
        .map(|bytes| <[u8; 32]>::from(Sha256::digest(bytes)));
    fs::write(
        out.join("worker.rs"),
        format!("const PIN: Option<[u8;32]> = {hash:?};"),
    )
    .unwrap();
    let gh = r"C:\Program Files\GitHub CLI\gh.exe";
    println!("cargo:rerun-if-changed={gh}");
    let gh_hash = fs::read(gh)
        .ok()
        .map(|bytes| <[u8; 32]>::from(Sha256::digest(bytes)));
    fs::write(
        out.join("github_cli.rs"),
        format!("const GH_PIN: Option<[u8;32]> = {gh_hash:?};"),
    )
    .unwrap();
    tauri_build::build()
}
