//! Bounded, read-only v2 index lookup. Resolve typed Git object chains in one pack.
//! The caller verifies the reconstructed Git object ID before using any parent.
use super::*;
use std::io::{Seek, SeekFrom};

const MAX: usize = 262144;
struct Pack {
    index: Vec<u8>,
    count: usize,
    data: File,
}
fn byte(input: &mut impl Read) -> Result<u8> {
    let mut b = [0];
    input.read_exact(&mut b)?;
    Ok(b[0])
}
fn length(input: &mut impl Read) -> Result<usize> {
    let mut n = 0;
    for shift in [0, 7, 14] {
        let b = byte(input)?;
        n |= usize::from(b & 127) << shift;
        if b < 128 {
            return Ok(n);
        }
    }
    Err("delta length".into())
}
fn delta(base: &[u8], mut patch: &[u8]) -> Result<Vec<u8>> {
    if length(&mut patch)? != base.len() {
        return Err("wrong base size".into());
    }
    let size = length(&mut patch)?;
    if size > MAX {
        return Err("large delta".into());
    }
    let mut out = Vec::with_capacity(size);
    while !patch.is_empty() {
        let op = byte(&mut patch)?;
        if op == 0 {
            return Err("reserved opcode".into());
        }
        let part = if op & 128 == 0 {
            let (literal, tail) = patch.split_at_checked(op as usize).ok_or("short literal")?;
            patch = tail;
            literal
        } else {
            let mut field = |start: usize, width: usize| -> Result<usize> {
                let mut n = 0;
                for i in 0..width {
                    if op & (1 << (start + i)) != 0 {
                        n |= usize::from(byte(&mut patch)?) << (8 * i)
                    }
                }
                Ok(n)
            };
            let pos = field(0, 4)?;
            let n = field(4, 3)?;
            let len = if n == 0 { 65536 } else { n };
            base.get(pos..pos.checked_add(len).ok_or("overflow")?)
                .ok_or("delta range")?
        };
        if out.len() + part.len() > size {
            return Err("delta overrun".into());
        }
        out.extend_from_slice(part);
    }
    if out.len() != size {
        return Err("partial delta".into());
    }
    Ok(out)
}
impl Pack {
    fn offset(&self, id: &[u8]) -> Result<Option<u64>> {
        let mut lo = 0;
        let mut hi = self.count;
        let names = 1032;
        while lo < hi {
            let mid = (lo + hi) / 2;
            let at = names + 20 * mid;
            match self.index[at..at + 20].cmp(id) {
                std::cmp::Ordering::Less => lo = mid + 1,
                std::cmp::Ordering::Greater => hi = mid,
                std::cmp::Ordering::Equal => {
                    let at = names + 24 * self.count + mid * 4;
                    let raw = number(&self.index[at..at + 4])?;
                    return Ok(Some(if raw < 0x80000000 {
                        raw as u64
                    } else {
                        let at = names + 28 * self.count + (raw & 0x7fffffff) * 8;
                        u64::from_be_bytes(self.index.get(at..at + 8).ok_or("offset")?.try_into()?)
                    }));
                }
            }
        }
        Ok(None)
    }
    fn resolve(
        &mut self,
        offset: u64,
        depth: u8,
        expected: u8,
        budget: &mut usize,
    ) -> Result<Vec<u8>> {
        if depth > 32 || offset < 12 || offset >= self.data.metadata()?.len() - 20 || *budget == 0 {
            return Err("pack budget".into());
        }
        *budget -= 1;
        self.data.seek(SeekFrom::Start(offset))?;
        let mut b = byte(&mut self.data)?;
        let kind = (b >> 4) & 7;
        let mut size = (b & 15) as usize;
        let mut shift = 4;
        while b >= 128 {
            if shift > 18 {
                return Err("large size".into());
            }
            b = byte(&mut self.data)?;
            size |= ((b & 127) as usize) << shift;
            shift += 7;
        }
        if size > MAX {
            return Err("object size".into());
        }
        let parent = match kind {
            v if v == expected => None,
            6 => {
                b = byte(&mut self.data)?;
                let mut back = u64::from(b & 127);
                while b >= 128 {
                    b = byte(&mut self.data)?;
                    back = back
                        .checked_add(1)
                        .and_then(|v| v.checked_mul(128))
                        .and_then(|v| v.checked_add(u64::from(b & 127)))
                        .ok_or("bad distance")?;
                }
                if back == 0 {
                    return Err("empty distance".into());
                }
                Some(offset.checked_sub(back).ok_or("offset")?)
            }
            7 => {
                let mut id = [0; 20];
                self.data.read_exact(&mut id)?;
                Some(self.offset(&id)?.ok_or("missing base")?)
            }
            _ => return Err("unexpected object type".into()),
        };
        let mut decoded = Vec::new();
        flate2::read::ZlibDecoder::new((&mut self.data).take(524288))
            .take(MAX as u64 + 1)
            .read_to_end(&mut decoded)?;
        if decoded.len() != size {
            return Err("wrong object size".into());
        }
        match parent {
            Some(at) => delta(&self.resolve(at, depth + 1, expected, budget)?, &decoded),
            None => Ok(decoded),
        }
    }
}
pub(super) struct Packs {
    items: Vec<Pack>,
    budget: usize,
}
impl Packs {
    pub fn load(repo: &Path) -> Result<Self> {
        let dir = repo.join(".git/objects/pack");
        let _pins = local_directory(&dir)?;
        let mut remaining = 32usize * 1024 * 1024;
        let mut items = Vec::new();
        for (i, e) in fs::read_dir(dir)?.enumerate() {
            if i >= 256 {
                return Err("pack limit".into());
            }
            let path = e?.path();
            if path.extension().is_none_or(|x| x != "idx") {
                continue;
            }
            let hash = oid(path
                .file_stem()
                .and_then(|n| n.to_str())
                .and_then(|n| n.strip_prefix("pack-"))
                .ok_or("index name")?)?;
            let idx = open(&path, false)?;
            let mut data = open(&path.with_extension("pack"), false)?;
            if links(&idx)? != 1
                || links(&data)? != 1
                || data.metadata()?.len() < 32
                || items.len() >= 32
            {
                return Err("pack unavailable".into());
            }
            let mut index = Vec::new();
            idx.take(remaining as u64 + 1).read_to_end(&mut index)?;
            remaining = remaining.checked_sub(index.len()).ok_or("index limit")?;
            let n = index.len();
            if n < 1072
                || &index[..8] != b"\xfftOc\0\0\0\x02"
                || checksum(&index[..n - 20])? != index[n - 20..]
                || hex(&index[n - 40..n - 20]) != hash
            {
                return Err("index checksum".into());
            }
            let count = number(&index[1028..1032])?;
            if count > (n - 1072) / 28 {
                return Err("index size".into());
            }
            let mut header = [0; 12];
            data.read_exact(&mut header)?;
            let mut tail = [0; 20];
            data.seek(SeekFrom::End(-20))?;
            data.read_exact(&mut tail)?;
            if &header[..4] != b"PACK"
                || !matches!(number(&header[4..8])?, 2 | 3)
                || number(&header[8..])? != count
                || hex(&tail) != hash
            {
                return Err("pack mismatch".into());
            }
            items.push(Pack { index, count, data })
        }
        Ok(Self {
            items,
            budget: 1024,
        })
    }
    pub fn object(&mut self, hash: &str, kind: &str) -> Result<Vec<u8>> {
        let mut id = [0; 20];
        for (i, b) in id.iter_mut().enumerate() {
            *b = u8::from_str_radix(&hash[i * 2..i * 2 + 2], 16)?;
        }
        for pack in &mut self.items {
            if let Some(at) = pack.offset(&id)? {
                let decoded = pack.resolve(
                    at,
                    0,
                    match kind {
                        "commit" => 1,
                        "blob" => 3,
                        _ => return Err("unsupported kind".into()),
                    },
                    &mut self.budget,
                )?;
                let mut data = format!("{kind} {}\0", decoded.len()).into_bytes();
                data.extend(decoded);
                return Ok(data);
            }
        }
        Err("object missing".into())
    }
}
#[test]
fn delta_bounds() -> Result<()> {
    assert_eq!(delta(b"abc", &[3, 4, 0x90, 3, 1, b'd'])?, b"abcd");
    for patch in [
        &[3, 2, 0x90, 3][..],
        &[3, 1, 0],
        &[3, 3, 0x91, 2, 3],
        &[3, 4, 2, 1],
    ] {
        assert!(delta(b"abc", patch).is_err())
    }
    Ok(())
}
