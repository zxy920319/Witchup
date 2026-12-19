//! Windows fixture reader. Never point at a real profile or drive root.
use serde_json::json;
use sha2::{Digest, Sha256};
use std::os::windows::ffi::OsStrExt;
use std::{
    collections::{BTreeMap, HashMap},
    fs, io,
    os::windows::{fs::MetadataExt, io::AsRawHandle},
    path::Path,
};
use windows_sys::Win32::Storage::FileSystem::*;
#[derive(Default)]
struct Scan {
    totals: [u64; 9],
    protected: u64,
    allocated: u64,
    standard: i64,
    hashes: HashMap<Vec<u8>, usize>,
    accesses: Vec<String>,
    skipped: BTreeMap<&'static str, usize>,
}
impl Scan {
    fn visit(&mut self, root: &Path, path: &Path) -> io::Result<()> {
        self.accesses.push(
            path.strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .to_string(),
        );
        for e in fs::read_dir(path)? {
            let e = e?;
            let p = e.path();
            let name = e.file_name().to_string_lossy().to_ascii_lowercase();
            let reason = match name.trim_end_matches([' ', '.']) {
                ".codex" | ".claude" | ".gemini" | ".opencode" | "private" | "sessions" => {
                    Some("excluded")
                }
                ".witchup-vault-hold" | ".disksense-hold" => Some("hold"),
                "denied" => {
                    self.totals[7] += 1;
                    continue;
                } // injected provider refusal
                _ => None,
            };
            if let Some(key) = reason {
                self.skip(key);
                continue;
            }
            let meta = e.metadata()?;
            let attr = meta.file_attributes();
            if attr & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                self.skip("reparse");
                continue;
            }
            if attr
                & (FILE_ATTRIBUTE_OFFLINE
                    | FILE_ATTRIBUTE_RECALL_ON_OPEN
                    | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS)
                != 0
            {
                self.skip("offline");
                continue;
            }
            if meta.is_dir() {
                self.visit(root, &p)?;
                continue;
            }
            if !meta.is_file() {
                continue;
            }
            self.accesses
                .push(p.strip_prefix(root).unwrap().to_string_lossy().to_string());
            let mut f = fs::File::open(&p)?;
            let mut info = FILE_STANDARD_INFO::default();
            if unsafe {
                GetFileInformationByHandleEx(
                    f.as_raw_handle(),
                    FileStandardInfo,
                    (&mut info as *mut FILE_STANDARD_INFO).cast(),
                    std::mem::size_of::<FILE_STANDARD_INFO>() as u32,
                )
            } == 0
            {
                return Err(io::Error::last_os_error());
            }
            let n = meta.len();
            self.standard += info.AllocationSize;
            let wide: Vec<_> = p.as_os_str().encode_wide().chain([0]).collect();
            let mut high = 0u32;
            let low = unsafe { GetCompressedFileSizeW(wide.as_ptr(), &mut high) };
            if low == u32::MAX {
                return Err(io::Error::last_os_error());
            }
            self.allocated += (high as u64) << 32 | low as u64;
            for (i, limit) in [(0, u64::MAX), (2, 1048576), (4, 65536)] {
                if n < limit {
                    self.totals[i] += n;
                    self.totals[i + 1] += 1;
                }
            }
            if name.ends_with(".db") {
                self.protected += 1
            }
            if info.NumberOfLinks == 1 {
                let mut sha = Sha256::new();
                io::copy(&mut f, &mut sha)?;
                *self.hashes.entry(sha.finalize().to_vec()).or_default() += 1;
            }
        }
        Ok(())
    }
    fn skip(&mut self, key: &'static str) {
        self.totals[8] += 1;
        *self.skipped.entry(key).or_default() += 1;
    }
}
fn main() -> io::Result<()> {
    let path = std::env::current_dir()?;
    assert!(
        path.file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("probe057-")
    );
    let mut scan = Scan::default();
    scan.visit(&path, &path)?;
    println!(
        "{}",
        json!({"summary":scan.totals,"allocated":scan.allocated,"standard":scan.standard,"protected":scan.protected,"duplicates":scan.hashes.values().filter(|n|**n>1).count(),"accesses":scan.accesses,"skips":scan.skipped})
    );
    Ok(())
}
