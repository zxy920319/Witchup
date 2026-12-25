//! Only the synthetic child takes a snapshot of itself. The parent creates
//! random private markers and never sends them to the child.
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Seek},
    process::{Command, Stdio},
};
use wumode_core::{Grant, Image, Result, page, recover, scan, scan_reconciled};

fn inspect_fixture() -> Result<()> {
    use windows_sys::Win32::System::{
        Console::{GetStdHandle, STD_INPUT_HANDLE},
        Diagnostics::Debug::{MiniDumpWithPrivateReadWriteMemory, MiniDumpWriteDump},
        Threading::{GetCurrentProcess, GetCurrentProcessId},
    };
    let fixture = std::env::current_dir()?;
    if std::env::temp_dir() != fixture
        || std::env::var_os("USERPROFILE").as_deref() != Some(fixture.as_os_str())
        || !fixture
            .file_name()
            .is_some_and(|s| s.to_string_lossy().starts_with("witchup-privacy-"))
    {
        return Err("expected isolated fixture".into());
    }
    let state = fixture.join("state");
    let root = fixture.join("data");
    let path = std::env::current_exe()?
        .ancestors()
        .find(|p| p.ends_with("debug") || p.ends_with("release"))
        .ok_or("missing build")?
        .join("WuMode-File-Worker.exe");
    let image = Image {
        digest: Sha256::digest(fs::read(&path)?).into(),
        path,
    };
    let grant = |hash| Grant::inventory(&root, &state, &[root.join("custom")], hash);
    recover(&state)?;
    for hash in [false, true] {
        let run = scan(&state, &image, &grant(hash)?, |_| {})?;
        assert_eq!((run.files, run.excluded), (1, 3));
    }
    let run = scan_reconciled(&state, &image, &grant(true)?, |_| {})?;
    let interrupted = grant(true)?;
    assert!(scan(&state, &image, &interrupted, |_| interrupted.revoke()).is_err());
    recover(&state)?;
    assert_eq!(wumode_core::history(&state)?[0].status, "cancelled");
    let visible = page(&state, run.id, "", 0)?;
    assert_eq!(visible.len(), 1);
    let mut monitor = wumode_core::monitor::Local::default();
    let id = monitor.start_with(Default::default());
    assert!(monitor.read(id).is_some());
    monitor.end(id);
    // The parent lends an anonymous delete-on-close file as the sole input
    // handle. No PID, dump destination or memory range is selectable.
    let ok = unsafe {
        MiniDumpWriteDump(
            GetCurrentProcess(),
            GetCurrentProcessId(),
            GetStdHandle(STD_INPUT_HANDLE),
            MiniDumpWithPrivateReadWriteMemory,
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
        )
    };
    if ok == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    std::hint::black_box(visible);
    Ok(())
}

fn marker() -> Result<String> {
    let dir = tempfile::Builder::new().rand_bytes(24).tempdir()?;
    Ok(dir
        .path()
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned())
}

#[test]
fn excluded_markers_stay_out_of_scanner_dump() -> Result<()> {
    if wumode_core::names::env_var_os("WUMODE_SYNTHETIC_DUMP_CHILD", "WITCHUP_SYNTHETIC_DUMP_CHILD").is_some() {
        return inspect_fixture();
    }
    let fixture = tempfile::Builder::new()
        .prefix("witchup-privacy-")
        .tempdir()?;
    let root = fixture.path().join("data");
    let state = fixture.path().join("state");
    fs::create_dir(&state)?;
    let mut forbidden = Vec::new();
    for dir in [".codex/sessions", ".dsh/sessions", "custom"] {
        let folder = root.join(dir);
        fs::create_dir_all(&folder)?;
        let name = marker()?;
        let body = marker()?;
        fs::write(folder.join(&name), &body)?;
        forbidden.push(Sha256::digest(body.as_bytes()).to_vec());
        for value in [name, body] {
            forbidden.push(value.encode_utf16().flat_map(u16::to_le_bytes).collect());
            forbidden.push(value.into_bytes());
        }
    }
    let public = marker()?;
    let content = marker()?;
    fs::write(root.join(&public), &content)?;
    let mut dump = tempfile::tempfile_in(fixture.path())?;
    let mut child = Command::new(std::env::current_exe()?)
        .args([
            "--exact",
            "excluded_markers_stay_out_of_scanner_dump",
            "--test-threads=1",
        ])
        .current_dir(fixture.path())
        .env_clear()
        .env(
            "SystemRoot",
            std::env::var_os("SystemRoot").ok_or("missing Windows")?,
        )
        .env("TEMP", fixture.path())
        .env(
            "windir",
            std::env::var_os("SystemRoot").ok_or("missing Windows")?,
        )
        .env("USERPROFILE", fixture.path())
        .env("LOCALAPPDATA", fixture.path())
        .env("APPDATA", fixture.path())
        .env("TMP", fixture.path())
        .env("WUMODE_SYNTHETIC_DUMP_CHILD", "1")
        .stdin(Stdio::from(dump.try_clone()?))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let start = std::time::Instant::now();
    while child.try_wait()?.is_none() {
        if start.elapsed() >= std::time::Duration::from_secs(60) {
            child.kill()?;
            child.wait()?;
            return Err("synthetic snapshot timed out".into());
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    let output = child.wait_with_output()?;
    assert!(
        output.status.success(),
        "synthetic snapshot failed: {}",
        output.status
    );
    dump.rewind()?;
    let mut data = Vec::new();
    dump.read_to_end(&mut data)?;
    assert!(data.starts_with(b"MDMP"));
    let contains = |v: &[u8]| {
        let mut literal = String::from("(?-u:");
        use std::fmt::Write;
        for b in v {
            write!(literal, "\\x{b:02x}").unwrap();
        }
        literal.push(')');
        regex::bytes::Regex::new(&literal).unwrap()
    };
    assert!(
        contains(public.as_bytes()).is_match(&data),
        "missing visible control"
    );
    let files = fs::read_dir(&state)?
        .map(|e| fs::read(e?.path()))
        .collect::<std::io::Result<Vec<_>>>()?;
    let digest = contains(&Sha256::digest(content.as_bytes()));
    assert!(
        files.iter().any(|file| digest.is_match(file)),
        "missing public hash"
    );
    for value in forbidden {
        let pattern = contains(&value);
        assert!(!pattern.is_match(&data));
        assert!(files.iter().all(|file| !pattern.is_match(file)));
        assert!(!pattern.is_match(&output.stdout) && !pattern.is_match(&output.stderr));
    }
    Ok(())
}
