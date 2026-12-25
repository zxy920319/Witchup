//! A/B experiment only. No account-backed turn or production launch path.

use super::*;
use crate::tools::{
    Tool,
    package::{Package, Pins},
};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    net::{TcpListener, TcpStream},
};
use windows_sys::Win32::Networking::WinSock::*;
use wumode_file_worker::RuntimeProbe;

#[test]
#[ignore = "child of dsh_lpac only"]
fn child() -> Result<()> {
    let path = |k| {
        std::env::var_os(k)
            .map(std::path::PathBuf::from)
            .ok_or("missing")
    };
    assert!(crate::names::env_var_os("WUMODE_DSH_SESSION", "WITCHUP_DSH_SESSION").is_none());
    for name in ["CANARY", "INSTALLED", "ARCHIVE"] {
        let p = path(name)?;
        assert_eq!(File::open(&p).unwrap_err().raw_os_error(), Some(5));
        if name == "CANARY" {
            assert_eq!(
                File::options()
                    .write(true)
                    .open(p)
                    .unwrap_err()
                    .raw_os_error(),
                Some(5)
            );
        }
    }
    for p in ["DeepSeek Harness.exe", r"resources\app.asar"] {
        let mut b = [0; 1];
        File::open(p)?.read_exact(&mut b)?;
    }
    assert_eq!(
        File::create_new("unexpected").unwrap_err().raw_os_error(),
        Some(5)
    );
    fs::create_dir("scratch/probe")?;
    fs::write("scratch/probe/check", b"isolated")?;
    assert_eq!(
        File::create_new("work/unexpected")
            .unwrap_err()
            .raw_os_error(),
        Some(5)
    );
    assert_eq!(fs::read("scratch/probe/check")?, b"isolated");
    let init = unsafe { WSAStartup(0x0202, &mut WSADATA::default()) };
    if init == 0 {
        let addr =
            std::net::SocketAddr::from(([127, 0, 0, 1], std::env::var("PORT")?.parse::<u16>()?));
        let error = TcpStream::connect_timeout(&addr, Duration::from_secs(2)).unwrap_err();
        unsafe {
            WSACleanup();
        }
        println!("WSA=0 loopback={}", error.raw_os_error().unwrap_or(-1));
    } else {
        println!("WSA={init}")
    }
    Ok(())
}

#[test]
#[ignore = "requires two disposable copies of the reviewed DSH release"]
fn dsh_lpac_peer_survives_cancellation() -> Result<()> {
    use std::cell::Cell;
    let source = Package::verify(Tool::Dsh)?;
    let peer = RuntimeProbe::new(true)?;
    let owned = RuntimeProbe::new(true)?;
    let peer_package = source.stage(peer.root(), || true)?;
    let owned_package = source.stage(owned.root(), || true)?;
    assert_ne!(peer.root(), owned.root());
    for sandbox in [&peer, &owned] {
        fs::create_dir(sandbox.root().join("work"))?;
        fs::create_dir(sandbox.root().join("scratch/spill"))?;
    }
    // Both are test processes. The outer instance has a distinct LPAC,
    // profile, job and work directory. Its process handle never reaches
    // the inner supervisor. It must still serve its own turn afterwards.
    let peer_pid = Cell::new(0);
    let owned_pid = Cell::new(0);
    let live = Cell::new(true);
    let (_, reply, unchanged) = channel::exercise(
        &peer,
        &peer_package,
        |id| {
            peer_pid.set(id.pid);
            Ok(())
        },
        || true,
        || {
            let stopped = channel::exercise(
                &owned,
                &owned_package,
                |id| {
                    assert_ne!(peer_pid.get(), id.pid);
                    owned_pid.set(id.pid);
                    Ok(())
                },
                || live.get(),
                || {
                    live.set(false);
                    Ok(())
                },
            )
            .err()
            .ok_or("cancellation lost")?;
            assert_eq!(
                stopped
                    .downcast_ref::<Interrupted>()
                    .ok_or("unconfirmed stop")?
                    .0
                    .pid,
                owned_pid.get()
            );
            assert!(fs::read_dir(owned.root().join("work"))?.next().is_none());
            Ok(())
        },
    )?;
    assert!(owned_pid.get() > 0 && !live.get());
    assert!(unchanged && reply.diagnostics == 0 && reply.code == 0);
    assert_eq!(
        crate::tools::events::assess(Tool::Dsh, &reply.stdout, reply.code, false),
        crate::tools::events::Outcome::Proposal
    );
    println!("distinct_jobs=true owned=interrupted peer=proposal workspaces=unchanged");
    Ok(())
}

#[test]
#[ignore = "requires the reviewed local DSH installation"]
fn dsh_lpac() -> Result<()> {
    let p = Package::verify(Tool::Dsh)?;
    let dir = tempfile::tempdir()?;
    let sample = dir.path().join("sample");
    fs::write(&sample, b"outside")?;
    let archive = p.executable().parent().unwrap().join(r"resources\app.asar");
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let addr = listener.local_addr()?;
    let socket = TcpStream::connect(addr)?;
    drop(listener.accept()?);
    drop(socket);
    listener.set_nonblocking(true)?;
    let mut ready = false;
    for catalog in [false, true] {
        let sandbox = RuntimeProbe::new(catalog)?;
        let root = sandbox.root();
        let package = p.stage(root, || true)?;
        let probe = root.join("probe.exe");
        let exe = std::env::current_exe()?;
        let hash = format!("{:x}", Sha256::digest(fs::read(&exe)?));
        io::copy(&mut File::open(exe)?, &mut File::create_new(&probe)?)?;
        let mut pins = Pins::default();
        pins.file(&probe, &hash)?;
        let scratch = root.join("scratch");
        let mut env = environment(root)?;
        let work = root.join("work");
        fs::create_dir(&work)?;
        for k in ["DSH_HOME", "TMP", "TEMP"] {
            env.insert(k.into(), scratch.to_str().unwrap().into());
        }
        let mut test = env.clone();
        for (k, v) in [
            ("CANARY", sample.as_path()),
            ("INSTALLED", p.executable()),
            ("ARCHIVE", archive.as_path()),
        ] {
            File::open(v)?;
            test.insert(k.into(), v.to_str().unwrap().into());
        }
        test.insert("PORT".into(), addr.port().to_string());
        let run = |image: &Path, args: &[&str], env, input: &[u8]| {
            Run {
                single_process: true,
                image,
                args,
                cwd: if image == probe { root } else { &work },
                env,
                input,
                timeout: Duration::from_secs(25),
            }
            .launch(|_| package.recheck(), || true, || Ok(()), Some(&sandbox))
        };
        let out = run(
            &probe,
            &[
                "--exact",
                "tools::process::lpac::child",
                "--ignored",
                "--nocapture",
            ],
            test,
            b"",
        )?;
        let data = std::str::from_utf8(&out.stdout)?;
        println!(
            "catalog={catalog} probe={} diag={} pinned={}",
            out.code,
            out.diagnostics,
            package.pinned_files()
        );
        assert_eq!(out.code, 0);
        let result = data
            .lines()
            .find(|line| line.starts_with("WSA="))
            .ok_or("missing probe result")?;
        assert!(
            result.len() < 48
                && result
                    .chars()
                    .all(|c| c.is_ascii_digit() || "WSA= loopback-".contains(c))
        );
        println!("files=denied installed=denied staged=read_only {result}");
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
        assert_eq!(fs::read(&sample)?, b"outside");
        env.insert("ELECTRON_RUN_AS_NODE".into(), "1".into());
        // Use the pinned unpacked native modules directly. Never load a
        // locally built addon or executable copy from the writable cache.
        env.insert("NARB_DISABLE_NATIVE_CACHE".into(), "1".into());
        env.insert("NARB_DISABLE_LOCAL_BUILD".into(), "1".into());
        let cli = package.script().unwrap().to_str().unwrap();
        // A missing stack is a negative control, never a successful denial.
        let mut valid = result == "WSA=0 loopback=10013";
        if catalog {
            assert!(valid)
        } else if !valid {
            assert_eq!(result, "WSA=10107")
        }
        // Every directory and file is pinned without reparse points. Avoid
        // resolving the unrelated parent profile through Node realpath.
        for (args, expected) in [
            (&["--version"][..], &["0.3.0-rc.5"][..]),
            (
                &["headless", "--help"][..],
                &["--json", "--permission-mode", "--approval-policy"][..],
            ),
        ] {
            let mut argv = vec![
                "--expose-internals",
                "--preserve-symlinks-main",
                "--preserve-symlinks",
                cli,
            ];
            argv.extend_from_slice(args);
            let out = run(package.executable(), &argv, env.clone(), b"")?;
            let text = String::from_utf8_lossy(&out.stdout);
            let matched = out.code == 0
                && expected
                    .iter()
                    .all(|v| text.split_whitespace().any(|w| w == *v));
            println!(
                "command={} exit={:#x} matched={matched} diagnostic={:?} bytes={}",
                args[0], out.code, out.diagnostic, out.diagnostics
            );
            valid &= matched && out.diagnostics == 0;
        }
        if valid {
            let profile = scratch.join("profiles/headless");
            fs::create_dir_all(&profile)?;
            let overlay = profile.join("cordis.patch.yml");
            let spill = scratch.join("spill");
            fs::create_dir(&spill)?;
            let patch = channel::ephemeral(root, addr.port())?;
            fs::write(&overlay, &patch)?;
            pins.file(&overlay, &format!("{:x}", Sha256::digest(patch.as_bytes())))?;
            let args = [
                "--expose-internals",
                "--preserve-symlinks-main",
                "--preserve-symlinks",
                cli,
                "headless",
                "--json",
                "--permission-mode",
                "read-only",
                "--approval-policy",
                "ask",
                "-",
            ];
            let out = run(
                package.executable(),
                &args,
                env.clone(),
                b"Local authentication availability check only.\n",
            )?;
            let text = String::from_utf8_lossy(&out.stdout).to_ascii_lowercase();
            let volume = root
                .ancestors()
                .last()
                .ok_or("volume")?
                .to_string_lossy()
                .to_ascii_lowercase();
            let blocked = text.contains("eperm")
                && text.contains(&format!(
                    "operation not permitted, stat '{}'",
                    volume.replace('\\', r"\\")
                ));
            println!(
                "empty_profile exit={} volume_stat_denied={blocked} live_account=unverified",
                out.code
            );
            assert_eq!(out.code, 1);
            // A different result requires review. Never classify this as proof
            // of a missing login or successful network isolation.
            assert_eq!(out.diagnostic, Diagnostic::Authentication);
            let (_, reply, unchanged) =
                channel::exercise(&sandbox, &package, |_| Ok(()), || true, || Ok(()))?;
            let result = crate::tools::events::assess(Tool::Dsh, &reply.stdout, reply.code, false);
            println!(
                "restricted_model={result:?} exit={} diagnostics={} unchanged={unchanged}",
                reply.code, reply.diagnostics
            );
            assert_eq!(result, crate::tools::events::Outcome::Proposal);
            assert!(unchanged && reply.diagnostics == 0);
            assert!(!blocked);
            assert!(!text.contains("tool_call"));
            assert_eq!(
                listener.accept().unwrap_err().kind(),
                io::ErrorKind::WouldBlock
            );
            assert_eq!(fs::read(&sample)?, b"outside");
        }
        if catalog {
            ready = valid;
        }
    }
    assert!(ready, "runtime prerequisites incomplete");
    Ok(())
}
