use sha2::{Digest, Sha256};
use std::{env, fs, path::PathBuf};
fn pin(name: &str) -> Option<[u8; 32]> {
    println!("cargo:rerun-if-env-changed={name}");
    let value = env::var_os(name)?;
    let raw = value.to_str().expect("invalid signing pin");
    assert!(
        raw.len() == 64 && raw.bytes().all(|b| b.is_ascii_hexdigit()),
        "invalid signing pin"
    );
    let bytes = std::array::from_fn(|i| u8::from_str_radix(&raw[2 * i..2 * i + 2], 16).unwrap());
    assert_ne!(bytes, [0; 32]);
    Some(bytes)
}
fn main() {
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    println!("cargo:rerun-if-env-changed=WUMODE_PACKAGE_WORKER");
    println!("cargo:rerun-if-env-changed=WITCHUP_PACKAGE_WORKER");
    let default_worker = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target")
        .join(env::var("PROFILE").unwrap())
        .join("WuMode-File-Worker.exe");
    let path = env::var_os("WUMODE_PACKAGE_WORKER")
        .or_else(|| env::var_os("WITCHUP_PACKAGE_WORKER"))
        .map(PathBuf::from)
        .unwrap_or(default_worker);
    println!("cargo:rerun-if-changed={}", path.display());
    let cert = pin("WUMODE_WORKER_CERT_SHA256").or_else(|| pin("WITCHUP_WORKER_CERT_SHA256"));
    let build = pin("WUMODE_WORKER_IMAGE_SHA256").or_else(|| pin("WITCHUP_WORKER_IMAGE_SHA256"));
    assert_eq!(cert.is_some(), build.is_some(), "both worker pins required");
    if env::var_os("CARGO_FEATURE_LOCAL_RC").is_some() {
        assert!(
            cert.is_some() && build.is_some(),
            "local candidate requires signed worker"
        );
        assert!(
            env::var_os("CARGO_FEATURE_SMOKE").is_none(),
            "no smoke builds in candidate"
        );
        assert!(
            pin("WUMODE_CLIENT_SHA256")
                .or_else(|| pin("WITCHUP_CLIENT_SHA256"))
                .is_some(),
            "missing Client pin"
        );
    }
    let mft = pin("WUMODE_MFT_IMAGE_SHA256").or_else(|| pin("WITCHUP_MFT_IMAGE_SHA256"));
    assert!(mft.is_none() || cert.is_some(),"MFT requires signed worker policy");
    let hash = build.or_else(|| {
        fs::read(&path)
            .ok()
            .map(|bytes| <[u8; 32]>::from(Sha256::digest(bytes)))
    });
    fs::write(
        out.join("worker.rs"),
        format!(
            "const PIN: Option<[u8;32]> = {hash:?};\nconst WORKER_CERT: Option<[u8;32]> = {cert:?};\nconst MFT_PIN: Option<[u8;32]> = {mft:?};"
        ),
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
