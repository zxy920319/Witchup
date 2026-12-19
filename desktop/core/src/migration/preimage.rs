//! Validate an explicitly selected legacy review batch without exporting
//! plaintext. Recovery requires separate file checks and approval.
use super::{Result, bounded_source};
use std::{
    path::Path,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{Foundation::LocalFree, Security::Cryptography::*};

struct Plain(CRYPT_INTEGER_BLOB);
impl Drop for Plain {
    fn drop(&mut self) {
        if !self.0.pbData.is_null() {
            unsafe {
                for i in 0..self.0.cbData as usize {
                    std::ptr::write_volatile(self.0.pbData.add(i), 0);
                }
                LocalFree(self.0.pbData.cast());
            }
        }
    }
}

#[derive(serde::Deserialize)]
struct Header<'a> {
    id: &'a str,
    state: &'a str,
    files: Vec<serde::de::IgnoredAny>,
}
fn verified(ciphertext: &mut [u8], key: &str) -> bool {
    let source = CRYPT_INTEGER_BLOB {
        cbData: ciphertext.len() as u32,
        pbData: ciphertext.as_mut_ptr(),
    };
    let mut out = Plain(CRYPT_INTEGER_BLOB::default());
    unsafe {
        if CryptUnprotectData(
            &source,
            null_mut(),
            null(),
            null(),
            null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out.0,
        ) == 0
            || out.0.pbData.is_null()
            || out.0.cbData > 4 * 1024 * 1024
        {
            return false;
        }
        let bytes = std::slice::from_raw_parts(out.0.pbData, out.0.cbData as usize);
        crate::unique::check(bytes).is_ok()
            && serde_json::from_slice::<Header<'_>>(bytes).is_ok_and(|r| {
                r.id == key
                    && (1..=12).contains(&r.files.len())
                    && matches!(
                        r.state,
                        "analyzed"
                            | "preview"
                            | "applying"
                            | "applied"
                            | "recovering"
                            | "rolled_back"
                    )
            })
    }
}
pub(super) fn read(path: &Path) -> Result<(String, Vec<u8>)> {
    let key = path
        .file_name()
        .and_then(|s| s.to_str())
        .and_then(|s| s.strip_prefix("review-"))
        .and_then(|s| s.strip_suffix(".dpapi"))
        .filter(|s| s.len() == 64 && s.bytes().all(|c| matches!(c,b'0'..=b'9'|b'a'..=b'f')))
        .ok_or("unrecognized journal")?;
    let mut ciphertext = bounded_source(path)?;
    if ciphertext.is_empty() || !verified(&mut ciphertext, key) {
        return Err("unverified journal, recovery frozen".into());
    }
    Ok((key.to_owned(), ciphertext))
}
