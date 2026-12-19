use sha2::{Digest, Sha256};
use std::{env, fs, path::PathBuf};
fn main() {
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    println!("cargo:rerun-if-env-changed=WITCHUP_PACKAGE_WORKER");
    let default_worker = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target")
        .join(env::var("PROFILE").unwrap())
        .join("witchup-file-worker.exe");
    let path = env::var_os("WITCHUP_PACKAGE_WORKER")
        .map(PathBuf::from)
        .unwrap_or(default_worker);
    println!("cargo:rerun-if-changed={}", path.display());
    let hash = fs::read(&path)
        .ok()
        .map(|bytes| <[u8; 32]>::from(Sha256::digest(bytes)));
    fs::write(
        out.join("worker.rs"),
        format!("const PIN: Option<[u8;32]> = {hash:?};"),
    )
    .unwrap();
    if env::var_os("CARGO_FEATURE_SMOKE").is_some() {
        let fixture = path.with_file_name("examples").join("truncated_worker.exe");
        println!("cargo:rerun-if-changed={}", fixture.display());
        let hash = fs::read(fixture)
            .ok()
            .map(|bytes| <[u8; 32]>::from(Sha256::digest(bytes)));
        fs::write(
            out.join("fault.rs"),
            format!("const FAULT_PIN: Option<[u8;32]> = {hash:?};"),
        )
        .unwrap();
    }
    tauri_build::build()
}
