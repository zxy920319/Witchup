//! Installation diagnostics never start a worker, open user databases or request a login.
use crate::tools::package::signed;
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{self, Write},
    os::windows::fs::OpenOptionsExt,
    path::Path,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Verified,
    Missing,
    Mismatch,
    UntrustedHost,
    UntrustedWorker,
}
pub fn inspect(pin: Option<[u8; 32]>) -> Status {
    let Ok(host) = std::env::current_exe() else {
        return Status::Missing;
    };
    check(&host, pin, |path, f| signed(path, f).is_ok())
}
fn check(host: &Path, pin: Option<[u8; 32]>, trust: impl Fn(&Path, &File) -> bool) -> Status {
    let Some(pin) = pin else {
        return Status::Missing;
    };
    let worker = host.with_file_name("WuMode-File-Worker.exe");
    let open = |p: &Path| File::options().read(true).share_mode(1).open(p);
    let (Ok(h), Ok(mut w)) = (open(host), open(&worker)) else {
        return Status::Missing;
    };
    let mut sha = Sha256::new();
    if io::copy(&mut w, &mut sha).is_err() || <[u8; 32]>::from(sha.finalize()) != pin {
        return Status::Mismatch;
    }
    if !trust(host, &h) {
        return Status::UntrustedHost;
    }
    if !trust(&worker, &w) {
        return Status::UntrustedWorker;
    }
    // Worker::spawn also verifies the private launch copy against this same embedded pin.
    Status::Verified
}

pub fn diagnose(status: Status, runtime: Option<&str>, version: &str) -> i32 {
    let code = match (runtime, status) {
        (None, _) => 20,
        (_, Status::Missing | Status::Mismatch) => 21,
        (_, Status::Verified) => 0,
        _ => 22,
    };
    let report = serde_json::json!({"version":version,"architecture":std::env::consts::ARCH,
 "protocol":std::str::from_utf8(witchup_file_worker::MAGIC).unwrap(),
 "webview2":runtime,"worker":status,"exit_code":code,
 "pairing":"not_checked","model":"not_checked","tool_login":"not_checked","tool_trust":"not_granted"});
    let _ = writeln!(io::stdout().lock(), "{report}");
    code
}
#[test]
fn matching_hash_and_both_signatures_are_required() -> crate::Result<()> {
    let tmp = tempfile::tempdir()?;
    let host = tmp.path().join("host.exe");
    let worker = tmp.path().join("WuMode-File-Worker.exe");
    std::fs::write(&host, b"host")?;
    let pin = Some(Sha256::digest(b"worker").into());
    assert_eq!(check(&host, pin, |_, _| true), Status::Missing);
    std::fs::write(&worker, b"old")?;
    assert_eq!(check(&host, pin, |_, _| panic!()), Status::Mismatch);
    std::fs::write(&worker, b"worker")?;
    assert_eq!(check(&host, pin, |p, _| p == host), Status::UntrustedWorker);
    assert_eq!(check(&host, pin, |p, _| p == worker), Status::UntrustedHost);
    assert_eq!(check(&host, pin, |_, _| true), Status::Verified);
    Ok(())
}

#[test]
fn missing_runtime_blocks_a_verified_host() {
    assert_eq!(diagnose(Status::Verified, None, "0.1.9"), 20);
    assert_eq!(diagnose(Status::Mismatch, Some("test"), "0.1.9"), 21);
}
