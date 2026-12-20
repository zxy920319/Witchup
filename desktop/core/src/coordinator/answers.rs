//! Only the final answer is persisted. Windows user protection and the
//! original intent bind a sealed row to one execution.
use super::*;
use sha2::{Digest, Sha256};
use std::ptr::{null, null_mut};
use windows_sys::Win32::{Foundation::LocalFree, Security::Cryptography::*};

struct Buffer(CRYPT_INTEGER_BLOB);
impl Drop for Buffer {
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
fn protect(k: &Intent, tag: &[u8; 32], bytes: &[u8], seal: bool) -> Result<Vec<u8>> {
    if bytes.is_empty() || bytes.len() > 131072 {
        return Err("invalid size".into());
    }
    let mut h = Sha256::new();
    h.update(b"witchup-final-v1");
    h.update(k.execution);
    h.update(k.device);
    h.update(k.request);
    h.update(k.digest);
    h.update(tag);
    local_data(h.finalize().into(), bytes, seal)
}
pub(crate) fn local_data(mut entropy: [u8; 32], bytes: &[u8], seal: bool) -> Result<Vec<u8>> {
    if bytes.is_empty() || bytes.len() > 131072 {
        return Err("invalid size".into());
    }
    let extra = CRYPT_INTEGER_BLOB {
        cbData: 32,
        pbData: entropy.as_mut_ptr(),
    };
    let data = CRYPT_INTEGER_BLOB {
        cbData: bytes.len() as u32,
        pbData: bytes.as_ptr().cast_mut(),
    };
    let mut out = Buffer(CRYPT_INTEGER_BLOB::default());
    unsafe {
        let ok = if seal {
            CryptProtectData(
                &data,
                null(),
                &extra,
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out.0,
            )
        } else {
            CryptUnprotectData(
                &data,
                null_mut(),
                &extra,
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out.0,
            )
        };
        if ok == 0 || out.0.pbData.is_null() || out.0.cbData > 131072 {
            return Err("local result unavailable".into());
        }
        Ok(std::slice::from_raw_parts(out.0.pbData, out.0.cbData as usize).to_vec())
    }
}
impl Ledger {
    pub(crate) fn save_text(
        &mut self,
        k: &Intent,
        tag: [u8; 32],
        answer: &str,
        live: impl Fn() -> bool,
    ) -> Result<()> {
        if answer.trim().is_empty() || answer.len() > 65536 || answer.contains('\0') {
            return Err("invalid final".into());
        }
        let sealed = protect(k, &tag, answer.as_bytes(), true)?;
        let proof: [u8; 32] = Sha256::digest(&sealed).into();
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !live() || tx.execute("UPDATE turns SET phase='proposed' WHERE execution=? AND device=? AND request=? AND snapshot=? AND workspace=? AND digest=? AND lease=? AND expires=? AND expires>unixepoch() AND phase='started'",params![k.execution,k.device,k.request,k.snapshot,k.workspace,k.digest,k.lease,k.expires])?!=1{return Err("intent changed".into())}
        tx.execute(
            "INSERT INTO final_text(execution,session_tag,sealed) VALUES(?,?,?)",
            params![k.execution, tag, sealed],
        )?;
        let exit: [u8; 32] = Sha256::digest(0u32.to_le_bytes()).into();
        tx.execute("INSERT INTO turn_events(execution,kind,proof) VALUES(?1,'result',?2),(?1,'exit_ok',?3)",params![k.execution,proof,exit])?;
        if !live() {
            return Err("withdrawn".into());
        }
        tx.commit()?;
        Ok(())
    }
    pub(crate) fn full_text(&self, k: &Intent) -> Result<String> {
        if self.existing(k)?.as_deref() != Some("proposed") {
            return Err("incomplete".into());
        }
        let (tag,sealed,proof):([u8;32],Vec<u8>,[u8;32])=self.0.query_row("SELECT session_tag,sealed,proof FROM final_text JOIN turn_events USING(execution) WHERE execution=? AND kind='result' AND length(sealed)<=131072",[k.execution],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
        let exit: [u8; 32] = self.0.query_row(
            "SELECT proof FROM turn_events WHERE execution=? AND kind='exit_ok'",
            [k.execution],
            |row| row.get(0),
        )?;
        if exit != <[u8; 32]>::from(Sha256::digest(0u32.to_le_bytes())) {
            return Err("invalid exit".into());
        }
        if proof != <[u8; 32]>::from(Sha256::digest(&sealed)) {
            return Err("changed receipt".into());
        }
        Ok(String::from_utf8(protect(k, &tag, &sealed, false)?)?)
    }
    pub(crate) fn latest_text(&self, before: Option<[u8; 16]>) -> Result<Option<[u8; 16]>> {
        Ok(self.0.query_row("SELECT execution FROM final_text JOIN desktop_requests USING(execution) JOIN turns USING(execution) WHERE phase='proposed' AND (?1 IS NULL OR final_text.rowid<(SELECT rowid FROM final_text WHERE execution=?1)) ORDER BY final_text.rowid DESC LIMIT 1",[before],|row|row.get(0)).optional()?)
    }
}
