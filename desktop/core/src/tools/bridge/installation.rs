//! Report presence separately from executable identity, authentication and permission.
//! Never launch a PATH candidate, sync a Skill, or change a URI registration.
use super::{CLIENT_SHA256, Pins, profile};
use crate::scan::{local_directory, open};
use std::{io::Write, path::Path, ptr::null_mut};
use windows_sys::{Win32::System::Registry::*, core::w};

#[derive(serde::Serialize)]
struct Inventory {
    client: &'static str,
    path_entry: Option<usize>,
    uri: &'static str,
    skill: &'static str,
}
fn registration() -> Result<Option<String>, ()> {
    let mut value = [0u16; 2048];
    let mut size = std::mem::size_of_val(&value) as u32;
    let rc = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Classes\witchup-core\shell\open\command"),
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
fn inspect(
    home: &Path,
    path: &std::ffi::OsStr,
    command: Result<Option<String>, ()>,
    expected: &str,
) -> Inventory {
    let bin = home.join(r".local\bin");
    let exe = bin.join("witchup.exe");
    let skill = home.join(r".agents\skills\witchup\SKILL.md");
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
pub fn run() -> i32 {
    let Ok(home) = profile() else { return 41 };
    let status = inspect(
        &home,
        &std::env::var_os("PATH").unwrap_or_default(),
        registration(),
        CLIENT_SHA256,
    );
    let json = serde_json::json!({"installation":status,"pairing":"not_checked","tool_trust":"not_granted","changes":0});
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
    let skill = home.join(r".agents\skills\witchup\SKILL.md");
    let env = std::env::join_paths([home, &bin])?;
    let expected = format!("{:x}", Sha256::digest(b"fixture"));
    let absent = inspect(home, &env, Ok(None), &expected);
    assert_eq!((absent.client, absent.uri), ("unavailable", "absent"));
    std::fs::create_dir_all(&bin)?;
    std::fs::create_dir_all(skill.parent().unwrap())?;
    std::fs::write(&skill, b"my edits")?;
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
    assert_eq!(
        (unknown.client, unknown.uri),
        ("unverified", "other_preserved")
    );
    assert_eq!(std::fs::read(skill)?, b"my edits");
    Ok(())
}
