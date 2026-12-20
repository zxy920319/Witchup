//! Windows projects NTFS metadata into FILE_LAYOUT_ENTRYs. This avoids
//! reading raw data runs and resident file contents from the volume.
use super::*;
use std::collections::{HashMap, HashSet};
use windows_sys::Win32::System::{IO::DeviceIoControl, Ioctl::*};

#[derive(Debug)]
pub(in crate::scan) struct Entry {
    pub id: u64,
    pub name: String,
    pub attr: u32,
    pub bytes: u64,
}
#[derive(Default)]
pub(in crate::scan) struct Table {
    pub dirs: HashMap<u64, Vec<Entry>>,
    pub retry: HashSet<u64>,
    pub count: usize,
    pub versions: [usize; 4],
    pub used: std::sync::atomic::AtomicUsize,
}
fn u32_at(b: &[u8], i: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(
        b.get(i..i + 4).ok_or("short field")?.try_into()?,
    ))
}
fn u64_at(b: &[u8], i: usize) -> Result<u64> {
    Ok(u64::from_le_bytes(
        b.get(i..i + 8).ok_or("short field")?.try_into()?,
    ))
}
fn text(b: &[u8], at: usize, len: u32) -> Result<String> {
    if len > 65536 || !len.is_multiple_of(2) {
        return Err("invalid length".into());
    }
    let bytes = b.get(at..at + len as usize).ok_or("short text")?;
    Ok(String::from_utf16(
        &bytes
            .as_chunks::<2>()
            .0
            .iter()
            .copied()
            .map(u16::from_le_bytes)
            .collect::<Vec<_>>(),
    )?)
}
fn advance(b: &[u8], off: u32, min: usize) -> Result<&[u8]> {
    let off = off as usize;
    if off < min || off >= b.len() {
        return Err("invalid layout offset".into());
    }
    Ok(&b[off..])
}
fn size(b: &[u8], mut offset: u32, versions: &mut [usize; 4]) -> Result<Option<u64>> {
    let mut at = b;
    let mut min = 40;
    let mut size = None;
    while offset != 0 {
        at = advance(at, offset, min)?;
        let version = u32_at(at, 0)?;
        versions[version.min(3) as usize] += 1;
        if !matches!(version, 1 | 2) {
            return Ok(None);
        }
        if at.len() < 48 {
            return Ok(None);
        }
        let len = u32_at(at, 44)?;
        // Only the unnamed NTFS $DATA stream contributes to logical size.
        let identifier = at
            .get(48..48 + len as usize)
            .ok_or("invalid stream length")?;
        if u32_at(at, 36)? == 0x80
            && matches!(
                identifier,
                b"" | b":\0:\0$\0D\0A\0T\0A\0" | b":\0$\0D\0A\0T\0A\0"
            )
        {
            let n = u64_at(at, 24)?;
            if n > i64::MAX as u64 || size.replace(n).is_some() {
                return Err("ambiguous data stream".into());
            }
        }
        min = 48 + len as usize;
        offset = u32_at(at, 4)?;
    }
    Ok(size)
}
impl Table {
    pub fn page(&mut self, buf: &[u8]) -> Result<()> {
        let n = u32_at(buf, 0)?;
        if n == 0 || n > buf.len() as u32 / 40 {
            return Err("invalid layout count".into());
        }
        let mut rest = advance(buf, u32_at(buf, 4)?, 16)?;
        let recent = (std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_secs()
            + 11644473600
            - 3600)
            * 10_000_000;
        for i in 0..n {
            if u32_at(rest, 0)? != 1 {
                return Err("unsupported file record".into());
            }
            let next = u32_at(rest, 4)?;
            if (next == 0) != (i + 1 == n) {
                return Err("incomplete layout".into());
            }
            let entry = if next == 0 {
                rest
            } else {
                let old = rest;
                rest = advance(rest, next, 40)?;
                &old[..next as usize]
            };
            let attr = u32_at(entry, 12)?;
            let id = u64_at(entry, 16)?;
            let mut off = u32_at(entry, 24)?;
            // NTFS internal records (including the root itself) aren't
            // ordinary directory entries. Do not silently drop user files.
            if (id & 0x0000_ffff_ffff_ffff) < 16 {
                continue;
            }
            if off == 0 {
                return Err("missing file name".into());
            }
            let bytes = if attr & FILE_ATTRIBUTE_DIRECTORY != 0 {
                Some(0)
            } else {
                size(entry, u32_at(entry, 28)?, &mut self.versions).unwrap_or(None)
            };
            // Directory enumeration is authoritative for hard-link size
            // caching, compressed/sparse files and pending writes.
            let extra = u32_at(entry, 32)? as usize;
            let active = extra != 0
                && attr & FILE_ATTRIBUTE_DIRECTORY == 0
                && (u64_at(entry, extra + 16)? >= recent || u64_at(entry, extra + 24)? >= recent);
            let mut links = Vec::new();
            let mut link = entry;
            let mut min = 40;
            while off != 0 {
                link = advance(link, off, min)?;
                let flags = u32_at(link, 4)?;
                let parent = u64_at(link, 8)?;
                let len = u32_at(link, 16)?;
                min = 24 + len as usize;
                off = u32_at(link, 0)?;
                if flags & FILE_LAYOUT_NAME_ENTRY_DOS != 0
                    && flags & FILE_LAYOUT_NAME_ENTRY_PRIMARY == 0
                {
                    continue;
                }
                links.push(parent);
                if active
                    || attr
                        & (FILE_ATTRIBUTE_COMPRESSED
                            | FILE_ATTRIBUTE_SPARSE_FILE
                            | FILE_ATTRIBUTE_SYSTEM
                            | FILE_ATTRIBUTE_ENCRYPTED
                            | FILE_ATTRIBUTE_REPARSE_POINT
                            | BLOCK)
                        != 0
                {
                    self.retry.insert(parent);
                }
                let name = text(link, 24, len)?;
                if name.is_empty()
                    || matches!(name.as_str(), "." | "..")
                    || name.contains(['\\', '/', ':', '\0'])
                    || parent == id
                {
                    return Err("invalid file component".into());
                }
                if let Some(bytes) = bytes {
                    self.count += 1;
                    if self.count > 4_000_000 {
                        return Err("layout budget".into());
                    }
                    self.dirs.entry(parent).or_default().push(Entry {
                        id,
                        name,
                        attr,
                        bytes,
                    });
                } else {
                    self.retry.insert(parent);
                }
            }
            if links.len() > 1 {
                self.retry.extend(links);
            }
        }
        Ok(())
    }
}

pub(super) const PAGE: usize = 1024 * 1024;
pub(super) const LIMIT: usize = 1536;
pub(super) fn pages(volume: &File, mut consume: impl FnMut(&[u8]) -> Result<()>) -> Result<()> {
    let mut req = QUERY_FILE_LAYOUT_INPUT {
        Flags: QUERY_FILE_LAYOUT_RESTART
            | QUERY_FILE_LAYOUT_INCLUDE_EXTRA_INFO
            | QUERY_FILE_LAYOUT_INCLUDE_NAMES
            | QUERY_FILE_LAYOUT_INCLUDE_STREAMS
            | QUERY_FILE_LAYOUT_INCLUDE_STREAMS_WITH_NO_CLUSTERS_ALLOCATED,
        ..Default::default()
    };
    let mut buf = vec![0u8; PAGE];
    for page in 0..LIMIT {
        let mut got = 0;
        let ok = unsafe {
            DeviceIoControl(
                volume.as_raw_handle(),
                FSCTL_QUERY_FILE_LAYOUT,
                std::ptr::from_ref(&req).cast(),
                size_of_val(&req) as u32,
                buf.as_mut_ptr().cast(),
                PAGE as u32,
                &mut got,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            let e = io::Error::last_os_error();
            if page != 0 && matches!(e.raw_os_error(), Some(18 | 38)) {
                return Ok(());
            }
            if e.raw_os_error() != Some(234) || got < 16 {
                return Err(e.into());
            }
        }
        if got < 16 || got as usize > PAGE {
            return Err("invalid layout response".into());
        }
        if u32_at(&buf, 0)? == 0 {
            return if page == 0 {
                Err("empty layout".into())
            } else {
                Ok(())
            };
        }
        consume(&buf[..got as usize])?;
        req.Flags &= !QUERY_FILE_LAYOUT_RESTART;
    }
    Err("layout budget exceeded".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn put(b: &mut [u8], i: usize, v: u32) {
        b[i..i + 4].copy_from_slice(&v.to_le_bytes());
    }
    fn page() -> Vec<u8> {
        let mut b = vec![0; 176];
        put(&mut b, 0, 1);
        put(&mut b, 4, 16);
        let f = &mut b[16..];
        put(f, 0, 1);
        put(f, 16, 42);
        put(f, 24, 40);
        put(f, 28, 96);
        let link = &mut f[40..];
        put(link, 4, 1);
        put(link, 8, 21);
        put(link, 16, 2);
        link[24..26].copy_from_slice(&('树' as u16).to_le_bytes());
        let stream = &mut f[96..];
        put(stream, 0, 1);
        put(stream, 24, 125);
        put(stream, 36, 128);
        b
    }
    #[test]
    fn data_versions_and_bounds() -> Result<()> {
        for version in [1, 2] {
            let mut b = page();
            put(&mut b, 112, version);
            let mut t = Table::default();
            t.page(&b)?;
            let e = &t.dirs[&21][0];
            assert_eq!((e.name.as_str(), e.id, e.bytes), ("树", 42, 125));
            assert!(t.retry.is_empty());
        }
        let mut b = page();
        put(&mut b, 112, 99);
        let mut t = Table::default();
        t.page(&b)?;
        assert!(t.retry.contains(&21));
        for n in 0..b.len() {
            let mut t = Table::default();
            assert!(t.page(&b[..n]).is_err() || t.retry.contains(&21));
        }
        for (i, v) in [(0, 2), (4, 1), (20, 1), (40, 0), (56, 1), (72, u32::MAX)] {
            let mut bad = page();
            put(&mut bad, i, v);
            assert!(Table::default().page(&bad).is_err());
        }
        Ok(())
    }
    #[test]
    fn ads_and_dos_names_do_not_count_as_primary() -> Result<()> {
        let mut b = page();
        put(&mut b, 156, 2);
        b[160] = b'x';
        let mut t = Table::default();
        t.page(&b)?;
        assert!(t.retry.contains(&21));
        put(&mut b, 60, FILE_LAYOUT_NAME_ENTRY_DOS);
        let mut t = Table::default();
        t.page(&b)?;
        assert!(t.dirs.is_empty());
        Ok(())
    }
}
