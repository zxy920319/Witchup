//! Report presence separately from executable identity, authentication and permission.
//! Never launch a PATH candidate, sync a Skill, or change a URI registration.
use super::{CLIENT_SHA256, Pins, profile};
use crate::scan::{local_directory, open};
use std::{io::Write, path::Path, ptr::null_mut};
use windows_sys::{Win32::System::Registry::*, core::w};

// Exact bytes emitted by CLIENT_SHA256 into an empty disposable profile.
const EMBEDDED_SKILL: &str = super::CLIENT_PINS.1;
fn skill_revision(path: &Path, expected: &str) -> &'static str {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let Some(parent) = path.parent() else {
        return "unverified";
    };
    let Ok(_pins) = local_directory(parent) else {
        return "unavailable";
    };
    let Ok(file) = open(path, false) else {
        return "unavailable";
    };
    let mut bytes = Vec::new();
    if crate::scan::links(&file).ok() != Some(1)
        || file.take(262145).read_to_end(&mut bytes).is_err()
        || bytes.len() > 262144
    {
        return "unverified";
    }
    if format!("{:x}", Sha256::digest(bytes)) == expected {
        "matches_embedded"
    } else {
        "different_preserved"
    }
}

#[derive(serde::Serialize)]
struct Inventory {
    client: &'static str,
    path_entry: Option<usize>,
    uri: &'static str,
    skill: &'static str,
    skill_revision: &'static str,
}
fn registration_at(path: windows_sys::core::PCWSTR) -> Result<Option<String>, ()> {
    let mut value = [0u16; 2048];
    let mut size = std::mem::size_of_val(&value) as u32;
    let rc = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            path,
            std::ptr::null(),
            RRF_RT_REG_SZ,
            null_mut(),
            value.as_mut_ptr().cast(),
            &mut size,
        )
    };
    match rc {
        2 => Ok(None),
        0 if size >= 2 && size.is_multiple_of(2) => {
            let data = &value[..size as usize / 2 - 1];
            if data.contains(&0) {
                return Err(());
            }
            String::from_utf16(data).map(Some).map_err(|_| ())
        }
        _ => Err(()),
    }
}
fn registration() -> Result<Option<String>, ()> {
    match registration_at(w!(r"Software\Classes\wumode-core\shell\open\command"))? {
        Some(command) => Ok(Some(command)),
        None => registration_at(w!(r"Software\Classes\witchup-core\shell\open\command")),
    }
}
fn inspect(
    home: &Path,
    path: &std::ffi::OsStr,
    command: Result<Option<String>, ()>,
    expected: &str,
) -> Inventory {
    let bin = home.join(r".local\bin");
    let exe = crate::names::cli_image(home);
    let skill = crate::names::skill_file(home);
    let present = |file: &Path| {
        let Ok(_parents) = local_directory(file.parent().unwrap()) else {
            return false;
        };
        open(file, false).is_ok()
    };
    let client = if Pins::default().file(&exe, expected).is_ok() {
        "matched"
    } else if present(&exe) {
        "unverified"
    } else {
        "unavailable"
    };
    let uri = match command {
        Ok(None) => "absent",
        Ok(Some(c))
            if exe
                .to_str()
                .is_some_and(|p| c.eq_ignore_ascii_case(&format!(r#""{p}" open-uri "%1""#))) =>
        {
            "points_to_independent_client"
        }
        Ok(Some(_)) => "other_preserved",
        Err(()) => "unverified",
    };
    Inventory {
        client,
        uri,
        skill_revision: skill_revision(&skill, EMBEDDED_SKILL),
        skill: if present(&skill) {
            "present_preserved"
        } else {
            "unavailable"
        },
        path_entry: std::env::split_paths(path)
            .position(|p| p.as_os_str().eq_ignore_ascii_case(bin.as_os_str()))
            .map(|i| i + 1),
    }
}
fn legacy_presence() -> serde_json::Value {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, ERROR_FILE_NOT_FOUND, ERROR_SUCCESS},
        Storage::FileSystem::SYNCHRONIZE,
        System::Threading::OpenMutexW,
    };
    let startup = |name| {
        let rc = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                w!(r"Software\Microsoft\Windows\CurrentVersion\Run"),
                name,
                RRF_RT_ANY,
                null_mut(),
                null_mut(),
                &mut 0,
            )
        };
        match rc {
            ERROR_SUCCESS => "present",
            ERROR_FILE_NOT_FOUND => "absent",
            _ => "unknown",
        }
    };
    let mutex = unsafe { OpenMutexW(SYNCHRONIZE, 0, w!(r"Local\DiskSenseDesktop")) };
    let desktop = if !mutex.is_null() {
        unsafe { CloseHandle(mutex) };
        "present"
    } else if std::io::Error::last_os_error().raw_os_error() == Some(2) {
        "absent"
    } else {
        "unknown"
    };
    serde_json::json!({
        "vault_startup":startup(w!("Witchup Vault")),
        "disksense_startup":startup(w!("DiskSense")),
        "session_desktop":desktop
    })
}
pub fn optional_versions() -> serde_json::Value {
    use crate::tools::{harness::pinned_version, package::Package, Tool};
    let client = profile().ok().map(|home| {
        inspect(
            &home,
            &std::env::var_os("PATH").unwrap_or_default(),
            registration(),
            CLIENT_SHA256,
        )
    });
    let tools = [
        Tool::Codex,
        Tool::Dsh,
        Tool::Grok,
        Tool::Gemini,
        Tool::Agy,
        Tool::OpenCode,
    ]
    .map(|tool| {
        let version = pinned_version(tool)
            .ok()
            .filter(|_| Package::verify(tool).is_ok());
        serde_json::json!({"tool":tool.name(),"matched_version":version})
    })
    .into_iter()
    .chain([serde_json::json!({
        "tool": Tool::Codebuddy.name(),
        "matched_version": crate::tools::harness::codebuddy_available()
            .unwrap_or(false)
            .then_some("npm-global"),
    })]);
    let tools: Vec<_> = tools.collect();
    serde_json::json!({"installation":client,"tools":tools,"protocol":"not_probed","tool_trust":"not_granted","changes":0})
}
pub fn run() -> i32 {
    let Ok(home) = profile() else { return 41 };
    let status = inspect(
        &home,
        &std::env::var_os("PATH").unwrap_or_default(),
        registration(),
        CLIENT_SHA256,
    );
    let json = serde_json::json!({"installation":status,"legacy":legacy_presence(),"pairing":"not_checked","tool_trust":"not_granted","changes":0});
    if writeln!(std::io::stdout().lock(), "{json}").is_err() {
        return 41;
    }
    if status.client == "matched" { 0 } else { 40 }
}
#[test]
fn no_client_and_unrelated_handlers_are_preserved() -> crate::Result<()> {
    use sha2::{Digest, Sha256};
    let dir = tempfile::tempdir()?;
    let home = dir.path();
    let bin = home.join(r".local\bin");
    let skill = home.join(r".agents\skills\wumode\SKILL.md");
    let env = std::env::join_paths([home, &bin])?;
    let expected = format!("{:x}", Sha256::digest(b"fixture"));
    let absent = inspect(home, &env, Ok(None), &expected);
    assert_eq!(absent.skill_revision, "unavailable");
    assert_eq!((absent.client, absent.uri), ("unavailable", "absent"));
    std::fs::create_dir_all(&bin)?;
    std::fs::create_dir_all(skill.parent().unwrap())?;
    std::fs::write(&skill, b"my edits")?;
    assert_eq!(
        skill_revision(&skill, &format!("{:x}", Sha256::digest(b"my edits"))),
        "matches_embedded"
    );
    let exe = bin.join("witchup.exe");
    std::fs::write(&exe, b"fixture")?;
    let matched = inspect(
        home,
        &env,
        Ok(Some(format!(r#""{}" open-uri "%1""#, exe.display()))),
        &expected,
    );
    assert_eq!(
        (matched.client, matched.path_entry, matched.uri),
        ("matched", Some(2), "points_to_independent_client")
    );
    std::fs::write(&exe, b"other")?;
    let unknown = inspect(home, &env, Ok(Some("different".into())), &expected);
    assert_eq!(unknown.skill_revision, "different_preserved");
    assert_eq!(
        (unknown.client, unknown.uri),
        ("unverified", "other_preserved")
    );
    assert_eq!(std::fs::read(skill)?, b"my edits");
    Ok(())
}
