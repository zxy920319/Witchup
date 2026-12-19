//! Bounded local Git metadata checks. Never run commands from a checkout.
//! Ordinary SHA-1 repositories with loose or indexed packed commits.
use super::*;
#[path = "git_clean.rs"]
mod git_clean;
#[path = "git_pack.rs"]
mod pack;
pub(super) use git_clean::{Expected, clean};
use std::io::Read;
use windows_sys::Win32::Security::Cryptography::{BCRYPT_SHA1_ALG_HANDLE, BCryptHash};

fn checksum(bytes: &[u8]) -> Result<[u8; 20]> {
    let mut out = [0; 20];
    if unsafe {
        BCryptHash(
            BCRYPT_SHA1_ALG_HANDLE,
            std::ptr::null(),
            0,
            bytes.as_ptr(),
            bytes.len().try_into()?,
            out.as_mut_ptr(),
            20,
        )
    } != 0
    {
        return Err("git checksum unavailable".into());
    }
    Ok(out)
}

fn number(bytes: &[u8]) -> Result<usize> {
    Ok(u32::from_be_bytes(bytes.try_into()?) as usize)
}
fn inspect_index(
    bytes: &[u8],
    folder: &str,
    held: &str,
    mut record: impl FnMut(&str, usize, &[u8]) -> Result<()>,
) -> Result<[u8; 32]> {
    let mut layout = Sha256::new();
    if bytes.len() < 32 || &bytes[..4] != b"DIRC" || !matches!(number(&bytes[4..8])?, 2 | 3) {
        return Err("unsupported index".into());
    }
    let (b, sum) = bytes.split_at(bytes.len() - 20);
    if checksum(b)? != sum {
        return Err("index changed".into());
    }
    let count = number(&b[8..12])?;
    if count > 100_000 {
        return Err("index limit".into());
    }
    let mut i = 12;
    for _ in 0..count {
        let entry = b.get(i..i + 62).ok_or("short entry")?;
        let flags = u16::from_be_bytes(entry[60..62].try_into()?);
        if flags & 0xf000 != 0 || !matches!(number(&entry[24..28])?, 0o100644 | 0o100755) {
            return Err("hidden, unmerged or special entry".into());
        }
        let length = b[i + 62..].iter().position(|v| *v == 0).ok_or("path")?;
        if length == 0 || usize::from(flags & 0xfff) != length.min(4095) {
            return Err("index name".into());
        }
        let name = std::str::from_utf8(&b[i + 62..i + 62 + length])?;
        let top = name.split('/').next().ok_or("index path")?;
        if name.contains(['\\', ':'])
            || name
                .split('/')
                .any(|p| p.is_empty() || p.ends_with(['.', ' ']))
            || [folder, held, ".gitmodules"]
                .iter()
                .any(|d| top.eq_ignore_ascii_case(d))
        {
            return Err("tracked or ambiguous payload".into());
        }
        record(name, number(&entry[24..28])?, &entry[40..60])?;
        layout.update(&entry[24..28]);
        layout.update(&entry[40..60]);
        layout.update(name.as_bytes());
        layout.update([0]);
        let end = i + (63 + length).next_multiple_of(8);
        if !b
            .get(i + 62 + length..end)
            .is_some_and(|pad| pad.iter().all(|v| *v == 0))
        {
            return Err("invalid padding".into());
        }
        i = end;
    }
    while i < b.len() {
        let ext = b.get(i..i + 8).ok_or("extension")?;
        if !ext[0].is_ascii_uppercase() {
            return Err("required extension".into());
        }
        i = i.checked_add(8 + number(&ext[4..])?).ok_or("size")?;
        if i > b.len() {
            return Err("truncated extension".into());
        }
    }
    Ok(layout.finalize().into())
}
pub(super) fn untracked(file: &File, folder: &str, held: &str) -> Result<[u8; 32]> {
    let mut index = Vec::new();
    file.take(16 * 1024 * 1024 + 1).read_to_end(&mut index)?;
    if index.len() > 16 * 1024 * 1024 {
        return Err("index too large".into());
    }
    inspect_index(&index, folder, held, |_, _, _| Ok(()))
}
fn oid(s: &str) -> Result<String> {
    if s.len() != 40 || !s.bytes().all(|b| b.is_ascii_hexdigit()) || s.bytes().all(|b| b == b'0') {
        return Err("unsupported oid".into());
    }
    Ok(s.to_ascii_lowercase())
}
fn loose(repo: &Path, hash: &str) -> Result<Vec<u8>> {
    let parent = repo.join(".git/objects").join(&hash[..2]);
    let _pins = local_directory(&parent)?;
    let f = exclusive(&parent.join(&hash[2..]))?;
    if links(&f)? != 1 || f.metadata()?.len() > 262144 {
        return Err("unsupported object".into());
    }
    let mut data = Vec::new();
    flate2::read::ZlibDecoder::new(f)
        .take(262145)
        .read_to_end(&mut data)?;
    Ok(data)
}
fn object(
    repo: &Path,
    hash: &str,
    kind: &str,
    packs: &mut Option<Option<pack::Packs>>,
) -> Result<Vec<u8>> {
    let data = match loose(repo, hash) {
        Ok(bytes) => bytes,
        Err(e)
            if e.downcast_ref::<io::Error>()
                .is_some_and(|e| e.kind() == io::ErrorKind::NotFound) =>
        {
            packs
                .get_or_insert_with(|| pack::Packs::load(repo).ok())
                .as_mut()
                .ok_or("no pack")?
                .object(hash, kind)?
        }
        Err(e) => return Err(e),
    };
    if data.len() > 262144 || hex(&checksum(&data)?) != hash {
        return Err("missing or changed commit".into());
    }
    let sep = data.iter().position(|c| *c == 0).ok_or("header")?;
    let payload = &data[sep + 1..];
    if data[..sep] != *format!("{kind} {}", payload.len()).as_bytes() {
        return Err("not commit".into());
    }
    Ok(payload.to_vec())
}
fn parents(
    repo: &Path,
    hash: &str,
    packs: &mut Option<Option<pack::Packs>>,
) -> Result<Vec<String>> {
    let payload = object(repo, hash, "commit", packs)?;
    let mut lines = payload.split(|b| *b == b'\n');
    oid(std::str::from_utf8(
        lines
            .next()
            .and_then(|l| l.strip_prefix(b"tree "))
            .ok_or("tree")?,
    )?)?;
    let mut out = Vec::new();
    for line in lines {
        let Some(p) = line.strip_prefix(b"parent ") else {
            break;
        };
        if out.len() >= 32 {
            return Err("parent limit".into());
        }
        out.push(oid(std::str::from_utf8(p)?)?);
    }
    Ok(out)
}
fn hex(input: &[u8]) -> String {
    use std::fmt::Write;
    let mut s = String::new();
    for byte in input {
        write!(s, "{byte:02x}").unwrap()
    }
    s
}
struct Tip {
    path: PathBuf,
    hash: String,
    _pins: Vec<File>,
}
fn tip(main: &Path, admin: &Path) -> Result<Tip> {
    let path = branch_path(main, admin)?;
    let common = main.join(".git");
    let mut pins = local_directory(&common)?;
    let mut current = common.clone();
    let mut missing = false;
    for component in path.parent().ok_or("branch")?.strip_prefix(&common)? {
        current.push(component);
        if absent(&current) {
            missing = true;
            break;
        }
        pins.push(open(&current, true)?);
    }
    let mut lock = path.as_os_str().to_owned();
    lock.push(".lock");
    if !missing && !absent(Path::new(&lock)) {
        return Err("ref busy".into());
    }
    let packed = missing || absent(&path);
    let source = if packed {
        common.join("packed-refs")
    } else {
        path.clone()
    };
    if packed && !absent(&common.join("packed-refs.lock")) {
        return Err("refs busy".into());
    }
    let file = open(&source, false)?;
    let limit = if packed { 4 * 1024 * 1024 } else { 64 };
    if links(&file)? != 1 || file.metadata()?.len() > limit {
        return Err("invalid ref".into());
    }
    let mut text = String::new();
    (&file).take(limit + 1).read_to_string(&mut text)?;
    let hash = if packed {
        let name = path
            .strip_prefix(&common)?
            .to_str()
            .ok_or("name")?
            .replace('\\', "/");
        let mut matches = text
            .lines()
            .filter_map(|line| line.split_once(' '))
            .filter(|(_, key)| *key == name);
        let value = oid(matches.next().ok_or("missing ref")?.0)?;
        if matches.next().is_some() {
            return Err("ambiguous ref".into());
        }
        value
    } else {
        oid(text.trim_end())?
    };
    pins.push(file);
    Ok(Tip {
        path,
        hash,
        _pins: pins,
    })
}
#[derive(serde::Serialize)]
pub struct LocalDelivery {
    pub head: String,
    pub target: String,
    pub checked: usize,
    pub included: Option<bool>,
}
impl Selection {
    /// Compare to the branch checked out in a separately selected main repository.
    pub fn local_delivery(
        &self,
        main: &Selection,
        dir: &Path,
        live: impl Fn() -> bool,
    ) -> Result<LocalDelivery> {
        if self.root == main.root || !live() {
            return Err("linked checkout required".into());
        }
        check_scope(dir, &self.root, &main.root)?;
        let admin = git_dir(&self.root, &main.root)?;
        let _admin = local_directory(&admin)?;
        let common = main.root.join(".git");
        let source = tip(&main.root, &admin)?;
        let dest = tip(&main.root, &common)?;
        if source.path == dest.path {
            return Err("same branch".into());
        }
        let available = || {
            [&admin, &common].iter().all(|p| {
                [
                    "locked",
                    "index.lock",
                    "HEAD.lock",
                    "MERGE_HEAD",
                    "rebase-merge",
                    "rebase-apply",
                ]
                .iter()
                .all(|v| absent(&p.join(v)))
            })
        };
        if !available() {
            return Err("git busy".into());
        }
        let mut locks = Vec::new();
        for path in [
            admin.join("HEAD"),
            common.join("HEAD"),
            admin.join("commondir"),
            self.root.join(".git"),
            admin.join("gitdir"),
        ] {
            locks.push(vec![open(&path, false)?]);
        }
        let head = source.hash.clone();
        let target = dest.hash.clone();
        let mut packs = None;
        let mut queue = std::collections::VecDeque::from([target.clone()]);
        let mut seen = std::collections::HashSet::new();
        let mut included = parents(&main.root, &head, &mut packs).ok().map(|_| false);
        while let Some(next) = queue.pop_front() {
            if !live() {
                return Err("revoked".into());
            }
            if !seen.insert(next.clone()) {
                continue;
            }
            if seen.len() > 512 {
                included = None;
                break;
            }
            let Ok(parents) = parents(&main.root, &next, &mut packs) else {
                included = None;
                continue;
            };
            if next == head {
                included = Some(true);
                break;
            }
            queue.extend(parents)
        }
        drop(locks);
        if !live()
            || !available()
            || git_dir(&self.root, &main.root)? != admin
            || tip(&main.root, &admin).map(|p| (p.path, p.hash))? != (source.path, head.clone())
            || tip(&main.root, &common).map(|p| (p.path, p.hash))? != (dest.path, target.clone())
        {
            return Err("changed".into());
        }
        Ok(LocalDelivery {
            head,
            target,
            checked: seen.len().min(512),
            included,
        })
    }
}
