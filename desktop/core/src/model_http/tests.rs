use super::*;
use windows_sys::Win32::Security::Credentials::*;
#[test]
#[ignore = "explicit disposable Windows session credential test"]
fn ephemeral_generic_bearer() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let slot = format!(
        "Witchup-test/{:?}/{}",
        dir.path().file_name().unwrap(),
        std::process::id()
    );
    let mut target = wide(&slot);
    assert_eq!(
        authorization(&slot).err().and_then(|e| e.raw_os_error()),
        Some(1168)
    );
    let mut token: Vec<u16> = "fixture-only".encode_utf16().collect();
    let credential = CREDENTIALW {
        Type: CRED_TYPE_GENERIC,
        TargetName: target.as_mut_ptr(),
        CredentialBlobSize: (token.len() * 2) as u32,
        CredentialBlob: token.as_mut_ptr().cast(),
        Persist: CRED_PERSIST_SESSION,
        ..Default::default()
    };
    unsafe { check(CredWriteW(&credential, 0))? };
    let read = authorization(&slot);
    unsafe { check(CredDeleteW(target.as_ptr(), CRED_TYPE_GENERIC, 0))? };
    let header = read?;
    assert!(header.reflected(b"prefix fixture-only end"));
    assert!(!header.reflected(b"ordinary answer"));
    assert!(authorization(&slot).is_err());
    Ok(())
}
