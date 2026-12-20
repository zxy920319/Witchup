//! Scoped transfer from parent environment into the DSH creation block.
//! The value never enters a String, the generic map, a command or a file.
use super::{BTreeMap, Result, wide};

use windows_sys::Win32::System::Environment::GetEnvironmentVariableW;

const NAME: &str = "DEEPSEEK_API_KEY";
const LIMIT: usize = 4096;
pub(super) struct Block(Vec<u16>);
impl Drop for Block {
    fn drop(&mut self) {
        for unit in &mut self.0 {
            // Clear on failure as well as immediately after CreateProcessW.
            unsafe { std::ptr::write_volatile(unit, 0) };
        }
    }
}
/// Owned by one opt-in invocation, never exposed to Tauri state or IPC.
pub struct LocalInput(Block, usize);
impl LocalInput {
    pub(in crate::tools) fn take() -> Result<Self> {
        let mut buf = Block(vec![0; LIMIT]);
        let name = wide(NAME);
        let len = unsafe {
            GetEnvironmentVariableW(name.as_ptr(), buf.0.as_mut_ptr(), LIMIT as u32) as usize
        };
        if len == 0 || len >= LIMIT {
            return Err("DSH key unavailable".into());
        }
        Ok(Self(buf, len))
    }
}
/// Call once on Windows before starting WebView, plugins or worker threads.
/// No lookup of the value on ordinary startup. Only this process is changed.
pub fn desktop_startup() -> Result<Option<LocalInput>> {
    let opted = cfg!(any(debug_assertions, feature = "local-rc"))
        && std::env::args_os()
            .skip(1)
            .eq(["--desktop-proposal", "--approve-dsh-api"]);
    let key = opted.then(LocalInput::take);
    // SAFETY: Windows process-local environment, single-threaded startup.
    unsafe { std::env::remove_var(NAME) };
    if unsafe { GetEnvironmentVariableW(wide(NAME).as_ptr(), std::ptr::null_mut(), 0) } != 0 {
        return Err("could not sanitize launch environment".into());
    }
    key.transpose()
}
impl Block {
    pub(super) fn ptr(&self) -> *const u16 {
        self.0.as_ptr()
    }
    pub(super) fn create(
        env: BTreeMap<String, String>,
        approval: Option<LocalInput>,
    ) -> Result<Self> {
        Self::build(env, approval.is_some(), move |slot| {
            let LocalInput(buf, len) = approval.expect("explicit grant");
            slot[..len].copy_from_slice(&buf.0[..len]);
            len
        })
    }
    fn build(
        env: BTreeMap<String, String>,
        approved: bool,
        fill: impl FnOnce(&mut [u16]) -> usize,
    ) -> Result<Self> {
        let mut before = Vec::new();
        let mut after = Vec::new();
        for (k, v) in env {
            if k.contains(['=', '\0']) || v.contains('\0') || k.eq_ignore_ascii_case(NAME) {
                return Err("invalid environment".into());
            }
            let target = if approved && k.as_str() > NAME {
                &mut after
            } else {
                &mut before
            };
            target.extend(wide(format!("{k}={v}")));
        }
        after.push(0);
        if !approved {
            before.push(0);
            return Ok(Self(before));
        }
        before.extend(format!("{NAME}=").encode_utf16());
        let offset = before.len();
        before.resize(offset + LIMIT + after.len(), 0);
        let mut block = Self(before);
        let len = fill(&mut block.0[offset..offset + LIMIT]);
        if len == 0
            || len >= LIMIT
            || block.0[offset + len] != 0
            || block.0[offset..offset + len]
                .iter()
                .any(|c| !(33..=126).contains(c))
        {
            return Err("DSH key unavailable".into());
        }
        let end = offset + len + 1;
        block.0[end..end + after.len()].copy_from_slice(&after);
        Ok(block)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_explicit_transfer_and_no_fallback() -> Result<()> {
        let vars = BTreeMap::from([("A".into(), "first".into()), ("X".into(), "last".into())]);
        let plain = Block::build(vars.clone(), false, |_| panic!())?;
        assert_eq!(plain.0, wide("A=first\0X=last\0"));
        let test = Block::build(vars.clone(), true, |s| {
            s[..4].copy_from_slice(&wide("abc"));
            3
        })?;
        let expected = wide("A=first\0DEEPSEEK_API_KEY=abc\0X=last\0");
        assert_eq!(test.0[..expected.len()], expected);
        for n in [0, 1, LIMIT, LIMIT + 1] {
            assert!(Block::build(vars.clone(), true, |_| n).is_err());
        }
        assert!(
            Block::build(
                BTreeMap::from([(NAME.to_lowercase(), "fake".into())]),
                false,
                |_| panic!()
            )
            .is_err()
        );
        Ok(())
    }
}
