//! Windows cross-repository test peer. The parent test runs the real Client
//! and a disposable Hub. Only the fixed DSH loopback fixture is reachable.
use serde::{Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use std::io::{BufRead, Write};
use wumode_core::{
    Result,
    coordinator::Ledger,
    delegation::{Capability, Desktop, Grant, Receipt, Request, Target},
    tools::{Registry, Tool, harness::dsh},
};
fn line() -> Result<Vec<u8>> {
    use std::io::Read;
    let mut b = Vec::new();
    if std::io::stdin()
        .lock()
        .take(4097)
        .read_until(b'\n', &mut b)?
        > 4096
        || b.pop() != Some(b'\n')
    {
        return Err("invalid test frame".into());
    }
    Ok(b)
}
fn read<T: DeserializeOwned + Serialize>() -> Result<T> {
    let b = line()?;
    let value: T = serde_json::from_slice(&b)?;
    if serde_json::to_vec(&value)? != b {
        return Err("noncanonical frame".into());
    }
    Ok(value)
}
fn send(v: impl Serialize) -> Result<()> {
    let mut out = std::io::stdout().lock();
    serde_json::to_writer(&mut out, &v)?;
    out.write_all(b"\n")?;
    out.flush()?;
    Ok(())
}
#[derive(Serialize)]
struct Plan {
    target: Target,
    capability: Capability,
    request: [u8; 16],
    approval: [u8; 16],
    worktree: [u8; 32],
    baseline: [u8; 32],
    input: [u8; 32],
}
fn main() -> Result<()> {
    match std::env::args().nth(1).as_deref() {
        Some("--synthetic") => (),
        Some("--synthetic-worker") => {
            let dir = std::env::current_dir()?;
            if dir.parent() != Some(std::env::temp_dir().as_path())
                || !dir
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|s| s.starts_with("witchup-link-"))
                || dir.read_dir()?.next().is_some()
            {
                return Err("empty temporary test directory required".into());
            }
            return execute(
                &dir,
                serde_json::from_str(&wumode_core::names::env_var("WUMODE_LINK_TEST_TARGET", "WITCHUP_LINK_TEST_TARGET")?)?,
            );
        }
        _ => return Err("test mode required".into()),
    }
    let target: Target = read()?;
    let binding: [u8; 16] = read()?;
    let dir = tempfile::Builder::new().prefix("witchup-link-").tempdir()?;
    // The supervisor knows only the fixture target and workspace binding.
    // The execution process owns all grants, actual requests and receipts.
    let status = std::process::Command::new(std::env::current_exe()?)
        .arg("--synthetic-worker")
        .current_dir(dir.path())
        .env(
            "WUMODE_LINK_TEST_TARGET",
            serde_json::to_string(&(target, binding))?,
        )
        .status()?;
    if status.success() {
        return Ok(()); // Cancelled before admission.
    }
    if status.code() != Some(41) || line()? != b"recover" {
        return Err("expected interrupted fixture".into());
    }
    recover(dir.path(), target)
}
fn execute(dir: &std::path::Path, (target, binding): (Target, [u8; 16])) -> Result<()> {
    let package = Registry::default().reviewed(Tool::Dsh, true)?;
    let mut desktop = Desktop::open(dir, target)?;
    let mut ledger = Ledger::open(dir)?;
    let plan = Plan {
        target,
        capability: Capability::DshProposal,
        request: [12; 16],
        approval: [13; 16],
        worktree: Sha256::digest(binding).into(),
        baseline: package.hash(),
        input: dsh::fixture_digest(),
    };
    send(&plan)?;
    send(desktop.offer(plan.capability)?)?;
    let grant: Grant = read()?;
    let local = desktop.accept(grant)?;
    let selected = Request {
        grant,
        request: plan.request,
        approval: plan.approval,
        worktree: plan.worktree,
        baseline: plan.baseline,
        input: plan.input,
    };
    let request = Request::parse(&line()?)?;
    let check = || local.confirm_delivery(&selected, send(grant).and_then(|_| line()));
    if request != selected || !check() {
        desktop.disconnect()?;
        println!("withdrawn");
        return Ok(());
    }
    let last = std::cell::Cell::new(std::time::Instant::now());
    let approved = |r: &Request| {
        if r != &selected || !local.valid() {
            return false;
        }
        if last.get().elapsed() >= std::time::Duration::from_millis(250) {
            if !check() {
                return false;
            }
            last.set(std::time::Instant::now());
        }
        true
    };
    let result = dsh::delegated_fixture(&package, &desktop, &mut ledger, &request, approved)?
        .ok_or("duplicate")?;
    if !result.passed() {
        return Err("DSH fixture failed".into());
    }
    if dsh::delegated_fixture(&package, &desktop, &mut ledger, &request, approved)?.is_some() {
        return Err("relaunched".into());
    }
    let pending = desktop.pending(&ledger, &request)?;
    if pending.len() != 5 {
        return Err("missing receipts".into());
    }
    send(&pending[0])?;
    // Skip destructors, including SQLite shutdown, before the first ACK.
    std::process::exit(41)
}
fn recover(dir: &std::path::Path, target: Target) -> Result<()> {
    let mut desktop = Desktop::open(dir, target)?;
    let ledger = Ledger::open(dir)?;
    let request = desktop.recovery_request(&ledger)?;
    send(desktop.reconcile_offer(&request)?)?;
    desktop.accept(read()?)?;
    for receipt in desktop.pending(&ledger, &request)? {
        send(receipt)?;
        let ack: Receipt = read()?;
        desktop.acknowledge(&ledger, &request, &ack)?;
    }
    if !desktop.pending(&ledger, &request)?.is_empty() {
        return Err("unconfirmed".into());
    }
    desktop.disconnect()?;
    println!("done");
    Ok(())
}
