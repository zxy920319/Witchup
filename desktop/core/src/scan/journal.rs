//! Opt-in NTFS quick inventory. See THIRD_PARTY.md for the RustyFiles sources.
use super::*;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use windows_sys::Win32::System::{IO::DeviceIoControl, Ioctl::*};

#[derive(Serialize, Deserialize)]
struct Cursor {
    id: u64,
    next: i64,
}
impl Cursor {
    fn valid(&self, j: &USN_JOURNAL_DATA_V0) -> bool {
        self.id == j.UsnJournalID
            && self.next >= j.FirstUsn.max(j.LowestValidUsn)
            && self.next <= j.NextUsn
    }
}
pub(super) fn query(root: &File) -> Result<USN_JOURNAL_DATA_V0> {
    let mut j = USN_JOURNAL_DATA_V0::default();
    let mut got = 0;
    let size = size_of_val(&j) as u32;
    if unsafe {
        DeviceIoControl(
            root.as_raw_handle(),
            FSCTL_QUERY_USN_JOURNAL,
            std::ptr::null(),
            0,
            std::ptr::from_mut(&mut j).cast(),
            size,
            &mut got,
            std::ptr::null_mut(),
        )
    } == 0
        || got < size
        || j.NextUsn < 0
    {
        return Err("unavailable journal".into());
    }
    Ok(j)
}
fn field<const N: usize>(b: &[u8], at: usize) -> Result<[u8; N]> {
    Ok(b.get(at..at + N).ok_or("short record")?.try_into()?)
}
fn records(mut b: &[u8], mut visit: impl FnMut(u64, u64)) -> Result<()> {
    while !b.is_empty() {
        let len = u32::from_le_bytes(field(b, 0)?) as usize;
        if len != 64
            || len > b.len()
            || u16::from_le_bytes(field(b, 4)?) != 2
            || u16::from_le_bytes(field(b, 56)?) != 0
        {
            return Err("unexpected journal record".into());
        }
        visit(
            u64::from_le_bytes(field(b, 8)?),
            u64::from_le_bytes(field(b, 16)?),
        );
        b = &b[len..];
    }
    Ok(())
}
#[derive(Serialize, Deserialize, Default)]
struct Directory {
    id: u64,
    #[serde(default, skip_serializing_if = "is_false")]
    retry: bool,
    children: Vec<String>,
    files: Vec<u64>,
    excluded: u64,
    bytes: u64,
}
fn is_false(value: &bool) -> bool {
    !*value
}
type Tree = HashMap<String, Directory>;
#[derive(Serialize, Deserialize)]
struct Snapshot {
    cursor: Cursor,
    tree: Tree,
}

impl Snapshot {
    fn dirty(&self, g: &Grant, root: &File, j: &USN_JOURNAL_DATA_V0) -> Result<HashSet<u64>> {
        if !self.cursor.valid(j) {
            return Err("journal gap".into());
        }
        if self.cursor.next == j.NextUsn {
            return Ok(HashSet::new());
        }
        // Keep only changed IDs in memory. All aliases are checked against
        // the compact per-directory lists, including out-of-scope writes.
        let mut changed = HashSet::new();
        replay(g, root, &self.cursor, j, |file, parent| {
            changed.insert(file);
            changed.insert(parent);
        })?;
        let mut dirty = HashSet::new();
        for d in self.tree.values() {
            g.check()?;
            if changed.contains(&d.id) || d.files.iter().any(|id| changed.contains(id)) {
                dirty.insert(d.id);
            }
        }
        Ok(dirty)
    }
}

pub(super) fn changes(
    g: &Grant,
    from: &USN_JOURNAL_DATA_V0,
    visit: impl FnMut(u64, u64),
) -> Result<USN_JOURNAL_DATA_V0> {
    let root = g.pins.last().ok_or("missing pin")?;
    let end = query(root)?;
    let cursor = Cursor {
        id: from.UsnJournalID,
        next: from.NextUsn,
    };
    if !cursor.valid(&end) {
        return Err("journal gap".into());
    }
    replay(g, root, &cursor, &end, visit)?;
    Ok(end)
}
fn replay(
    g: &Grant,
    root: &File,
    cursor: &Cursor,
    j: &USN_JOURNAL_DATA_V0,
    mut visit: impl FnMut(u64, u64),
) -> Result<()> {
    let mut req = READ_USN_JOURNAL_DATA_V1 {
        StartUsn: cursor.next,
        ReasonMask: u32::MAX,
        UsnJournalID: cursor.id,
        MinMajorVersion: 2,
        MaxMajorVersion: 2,
        ..Default::default()
    };
    let mut buf = vec![0u8; 65536];
    for _ in 0..256 {
        if req.StartUsn == j.NextUsn {
            return Ok(());
        }
        g.check()?;
        let mut got = 0;
        if unsafe {
            DeviceIoControl(
                root.as_raw_handle(),
                FSCTL_READ_UNPRIVILEGED_USN_JOURNAL,
                std::ptr::from_ref(&req).cast(),
                size_of_val(&req) as u32,
                buf.as_mut_ptr().cast(),
                buf.len() as u32,
                &mut got,
                std::ptr::null_mut(),
            )
        } == 0
            || got < 8
        {
            return Err("journal unavailable".into());
        }
        let next = i64::from_le_bytes(field(&buf, 0)?);
        if next <= req.StartUsn {
            return Err("journal stalled".into());
        }
        records(&buf[8..got as usize], &mut visit)?;
        req.StartUsn = next.min(j.NextUsn);
    }
    Err("journal replay budget exceeded".into())
}

pub(super) fn identity(handle: &File) -> Result<u64> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    if unsafe { GetFileInformationByHandle(handle.as_raw_handle(), &mut info) } == 0 {
        return Err(io::Error::last_os_error().into());
    }
    Ok((u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow))
}

// Obtain NTFS file references, sizes and names in a single directory read.
fn list(dir: &File, mut visit: impl FnMut(String, u32, u64, u64) -> Result<()>) -> Result<()> {
    let mut buf = vec![0u64; 8192];
    let mut class = FileIdBothDirectoryRestartInfo;
    loop {
        if unsafe {
            GetFileInformationByHandleEx(dir.as_raw_handle(), class, buf.as_mut_ptr().cast(), 65536)
        } == 0
        {
            let e = io::Error::last_os_error();
            return if e.raw_os_error() == Some(18) {
                Ok(())
            } else {
                Err(e.into())
            };
        }
        class = FileIdBothDirectoryInfo;
        // The aligned allocation is initialized. Check each variable-length
        // record before reading the UTF-16 tail, including the final one.
        let mut b = unsafe { std::slice::from_raw_parts(buf.as_ptr().cast::<u8>(), 65536) };
        loop {
            let next = u32::from_le_bytes(field(b, 0)?) as usize;
            let len = u32::from_le_bytes(field(b, 60)?) as usize;
            let start = std::mem::offset_of!(FILE_ID_BOTH_DIR_INFO, FileName);
            if len == 0
                || !len.is_multiple_of(2)
                || next != 0 && (next < start + len || next >= b.len())
            {
                return Err("invalid directory record".into());
            }
            let raw = b.get(start..start + len).ok_or("short directory record")?;
            let name = String::from_utf16(
                &raw.as_chunks::<2>()
                    .0
                    .iter()
                    .copied()
                    .map(u16::from_le_bytes)
                    .collect::<Vec<_>>(),
            )?;
            if name != "." && name != ".." {
                visit(
                    name,
                    u32::from_le_bytes(field(b, 56)?),
                    u64::from_le_bytes(field(b, 40)?),
                    u64::from_le_bytes(field(
                        b,
                        std::mem::offset_of!(FILE_ID_BOTH_DIR_INFO, FileId),
                    )?),
                )?;
            }
            if next == 0 {
                break;
            }
            b = &b[next..];
        }
    }
}

struct Walk<'a> {
    g: &'a Grant,
    tx: &'a rusqlite::Connection,
    summary: &'a mut Summary,
    previous: i64,
    old: Tree,
    dirty: HashSet<u64>,
    next: Tree,
    listed: usize,
    rows: Vec<(String, u64, &'static str)>,
    compare: bool,
    matched: u64,
    resized: u64,
    progress: &'a mut dyn FnMut(&Summary),
}
impl Walk<'_> {
    fn walk(&mut self, handle: &File, rel: String, depth: u16) -> Result<()> {
        self.g.check()?;
        if depth > 128 {
            return Err("deep directory".into());
        }
        let id = identity(handle)?;
        let prefix = if rel.is_empty() {
            String::new()
        } else {
            format!("{rel}\\")
        };
        let cached = self
            .old
            .remove(&rel)
            .filter(|d| !d.retry && d.id == id && !self.dirty.contains(&id));
        let mut d = if let Some(d) = cached {
            self.tx.prepare_cached("INSERT OR REPLACE INTO discovery_markers SELECT ?,parent,name,kind FROM discovery_markers WHERE run=? AND parent=? AND kind NOT LIKE '!%'")?.execute(params![self.summary.id,self.previous,rel])?;
            if !d.files.is_empty() {
                // In binary collation ']' immediately follows '\'. Restrict
                // the index range first and then exclude deeper descendants.
                let sql = r"INSERT INTO entries(run,path,bytes,category)
                   SELECT ?1,path,bytes,category FROM entries WHERE run=?2 AND path>=?3 AND path<?4
                   AND instr(substr(path,length(?3)+1),'\')=0";
                let mut copy = self.tx.prepare_cached(if d.children.is_empty() {
                    "INSERT INTO entries(run,path,bytes,category) SELECT ?1,path,bytes,category FROM entries WHERE run=?2 AND path>=?3 AND path<?4"
                } else {sql})?;
                self.matched += d.files.len() as u64;
                let upper = if rel.is_empty() {
                    String::from("\u{10ffff}\u{10ffff}")
                } else {
                    format!("{rel}]")
                };
                if copy.execute(params![self.summary.id, self.previous, prefix, upper])?
                    != d.files.len()
                {
                    return Err("snapshot mismatch".into());
                }
            }
            d
        } else {
            self.listed += 1;
            let mut d = Directory {
                id,
                ..Default::default()
            };
            let mut lookup = self
                .tx
                .prepare_cached("SELECT bytes FROM entries WHERE run=? AND path=?")?;
            let mut visit = |name: String, attr: u32, bytes: u64, file: u64| -> Result<()> {
                self.g.check()?;
                if private(&name)
                    && let Some(m) = marker(self.g, &self.g.root.join(&rel), &name, attr)
                {
                    insert_marker(self.tx, self.summary.id, &m)?
                }
                if private(&name)
                    || !self.g.excludes.is_empty()
                        && self.g.excludes.contains(
                            &self
                                .g
                                .root
                                .join(&rel)
                                .join(&name)
                                .to_string_lossy()
                                .to_lowercase(),
                        )
                {
                    d.excluded += 1;
                } else if attr & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                    d.retry = true;
                    self.summary.links += 1;
                } else if attr & BLOCK != 0 {
                    d.retry = true;
                    self.summary.offline += 1;
                } else if attr & FILE_ATTRIBUTE_DIRECTORY != 0 {
                    d.children.push(name);
                } else {
                    let label = format!("{prefix}{name}");
                    let path = Path::new(&label);
                    let bytes = if bytes == 0 {
                        quick::check_empty(&self.g.root.join(path))
                    } else {
                        bytes
                    };
                    let kind = crate::models::category(path, bytes, category(path));
                    if self.compare
                        && let Some(old) = lookup
                            .query_row(params![self.previous, label], |r| r.get::<_, u64>(0))
                            .optional()?
                    {
                        self.matched += 1;
                        self.resized += u64::from(old != bytes);
                    }
                    self.rows.push((label, bytes, kind));
                    if self.rows.len() == 512 {
                        quick::insert_rows(self.tx, self.summary.id, &self.rows)?;
                        self.rows.clear();
                    }
                    d.files.push(file);
                    d.bytes = d.bytes.checked_add(bytes).ok_or("size overflow")?;
                }
                Ok(())
            };
            // Only use projected metadata after opening this directory as
            // the caller. The volume root and ambiguous attributes use Win32.
            if depth != 0
                && let Some(entries) = self
                    .g
                    .layout
                    .as_ref()
                    .and_then(|table| table.children_by_id(id))
            {
                for entry in entries {
                    visit(entry.name.clone(), entry.attr, entry.bytes, entry.id)?;
                }
            } else {
                list(handle, visit)?;
            }
            d
        };
        self.summary.files += d.files.len() as u64;
        self.summary.bytes = self
            .summary
            .bytes
            .checked_add(d.bytes)
            .ok_or("size overflow")?;
        self.summary.excluded += d.excluded;
        (self.progress)(self.summary);
        for name in &d.children {
            self.g.check()?;
            if name.is_empty()
                || name.contains(['\\', '/', ':', '\0'])
                || matches!(name.as_str(), "." | "..")
                || private(name)
            {
                return Err("invalid cached child".into());
            }
            let child = format!("{prefix}{name}");
            let path = self.g.root.join(&child);
            if self
                .g
                .excludes
                .contains(&path.to_string_lossy().to_lowercase())
            {
                return Err("excluded child".into());
            }
            // Relist this parent next time without persisting denied names.
            let Ok(pin) = open(&path, true) else {
                d.retry = true;
                self.summary.errors += 1;
                continue;
            };
            self.walk(&pin, child, depth + 1)?;
        }
        if d.retry {
            d.children.clear();
        }
        self.next.insert(rel, d);
        Ok(())
    }
}
// Bind the manifest to this grant, policy version and run. The database
// is never an authority for a new grant or a path outside the pinned tree.
fn seal_key(g: &Grant, run: i64) -> Result<[u8; 32]> {
    let mut hash = Sha256::new();
    hash.update(b"quick-journal-v3");
    hash.update(g.scope()?);
    hash.update(g.root.to_str().ok_or("invalid root")?);
    hash.update(run.to_le_bytes());
    Ok(hash.finalize().into())
}

// Bound both the stored blob and its expanded representation.
const MAX_JSON: usize = 192 * 1024 * 1024;
fn encode(snapshot: &Snapshot) -> Result<Vec<u8>> {
    use std::io::Write;
    let data = serde_json::to_vec(snapshot)?;
    if data.len() > MAX_JSON {
        return Err("large snapshot".into());
    }
    if data.len() < 65536 {
        return Ok(data);
    }
    let mut out = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    out.write_all(&data)?;
    Ok(out.finish()?)
}
fn decode(data: &[u8]) -> Result<Snapshot> {
    use std::io::Read;
    if data.first() == Some(&b'{') {
        return Ok(serde_json::from_slice(data)?);
    }
    let mut json = Vec::new();
    flate2::read::ZlibDecoder::new(data)
        .take(MAX_JSON as u64 + 1)
        .read_to_end(&mut json)?;
    if json.len() > MAX_JSON {
        return Err("large snapshot".into());
    }
    Ok(serde_json::from_slice(&json)?)
}

fn attempt(
    g: &Grant,
    tx: &rusqlite::Connection,
    s: &mut Summary,
    seed: Option<(i64, u64, u64)>,
    previous: Option<(i64, u64, u64)>,
    progress: &mut dyn FnMut(&Summary),
) -> Result<usize> {
    let root = g.pins.last().ok_or("missing root")?;
    let mut fs = [0u16; 16];
    if unsafe {
        GetVolumeInformationByHandleW(
            root.as_raw_handle(),
            std::ptr::null_mut(),
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            fs.as_mut_ptr(),
            16,
        )
    } == 0
        || fs[..5] != [78, 84, 70, 83, 0]
    {
        return Err("not NTFS".into());
    }
    let start = query(root)?;
    let mut old = Tree::new();
    let mut dirty = HashSet::new();
    let mut prior = 0;
    if let Some((id, files, bytes)) = seed {
        let saved=tx.query_row(
            "SELECT data,digest FROM quick_journal JOIN checkpoint USING(run)
             WHERE run=? AND files=? AND bytes=? AND length(data)<=67108864 AND length(digest)<=131072",
            params![id,files,bytes],
            |r|Ok((r.get::<_,Vec<u8>>(0)?,r.get::<_,Vec<u8>>(1)?))
        ).optional()?;
        if let Some((data, digest)) = saved
            && let Ok(expected) = crate::coordinator::local_data(seal_key(g, id)?, &digest, false)
            && Sha256::digest(&data)[..] == expected
            && let Ok(snapshot) = decode(&data)
            && let Ok(matches) = snapshot.dirty(g, root, &start)
        {
            prior = id;
            dirty = matches;
            old = snapshot.tree;
        }
    }
    if g.mft.is_some() && g.layout.is_none() && prior == 0 {
        return Err("cold MFT scan".into());
    }
    let mut walk = Walk {
        g,
        tx,
        summary: s,
        previous: prior,
        old,
        dirty,
        next: Tree::new(),
        listed: 0,
        rows: Vec::with_capacity(512),
        compare: previous.is_some_and(|(id, _, _)| id == prior),
        matched: 0,
        resized: 0,
        progress,
    };
    walk.walk(root, String::new(), 0)?;
    if !walk.rows.is_empty() {
        quick::insert_rows(tx, walk.summary.id, &walk.rows)?;
    }
    let snapshot = Snapshot {
        cursor: Cursor {
            id: start.UsnJournalID,
            next: start.NextUsn,
        },
        tree: walk.next,
    };
    let end = query(root)?;
    if !snapshot.cursor.valid(&end)
        || end.NextUsn != start.NextUsn && !snapshot.dirty(g, root, &end)?.is_empty()
    {
        return Err("scope changed during scan".into());
    }
    let data = encode(&snapshot)?;
    if data.len() > 67108864 {
        return Err("large snapshot".into());
    }
    tx.execute(
        "INSERT INTO quick_journal VALUES(?,?,?,?)",
        params![
            walk.summary.id,
            data,
            crate::coordinator::local_data(
                seal_key(g, walk.summary.id)?,
                &Sha256::digest(&data),
                true
            )?,
            walk.listed
        ],
    )?;
    // Checkpoint triggers invalidate any mutated source rows. Each
    // copied row is an exact match; only freshly listed paths need lookups.
    if let Some((id, files, bytes)) = previous
        && prior == id
        && walk.summary.errors == 0
        && walk.summary.links == 0
        && walk.summary.offline == 0
    {
        let s = walk.summary;
        s.change = Some(crate::store::Change {
            added: s.files.checked_sub(walk.matched).ok_or("bad count")?,
            removed: files.checked_sub(walk.matched).ok_or("bad count")?,
            resized: walk.resized,
            delta: i64::try_from(s.bytes)? - i64::try_from(bytes)?,
            same_size: Some(crate::store::SameSize {
                changed: 0,
                unverified: walk.matched - walk.resized,
            }),
        });
    }
    Ok(walk.listed)
}
pub(super) fn index(
    g: &Grant,
    tx: &rusqlite::Transaction<'_>,
    s: &mut Summary,
    seed: Option<(i64, u64, u64)>,
    previous: Option<(i64, u64, u64)>,
    mut progress: impl FnMut(&Summary),
) -> Result<()> {
    if let Some(request) = &g.mft {
        s.mft_directories = Some(0);
        if !request.take() {
            return quick::index(g, tx, s, progress);
        }
        if seed.is_some() && try_index(g, tx, s, seed, previous, &mut progress)? {
            return Ok(());
        }
        g.check_root()?;
        return mft::index(g, tx, s, progress);
    }
    if g.journal && g.extra.is_empty() && try_index(g, tx, s, seed, previous, &mut progress)? {
        return Ok(());
    }
    quick::index(g, tx, s, progress)
}

pub(super) fn try_index(
    g: &Grant,
    tx: &rusqlite::Transaction<'_>,
    s: &mut Summary,
    seed: Option<(i64, u64, u64)>,
    previous: Option<(i64, u64, u64)>,
    progress: &mut dyn FnMut(&Summary),
) -> Result<bool> {
    tx.execute_batch("SAVEPOINT journal_walk")?;
    let mut candidate = s.clone();
    if let Ok(listed) = attempt(g, tx, &mut candidate, seed, previous, progress) {
        tx.execute_batch("RELEASE journal_walk")?;
        candidate.journal_directories = Some(listed);
        *s = candidate;
        return Ok(true);
    }
    tx.execute_batch("ROLLBACK TO journal_walk; RELEASE journal_walk")?;
    g.check()?;
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn boundaries() {
        let mut j = USN_JOURNAL_DATA_V0 {
            UsnJournalID: 4,
            FirstUsn: 10,
            NextUsn: 22,
            ..Default::default()
        };
        let cursor = Cursor { id: 4, next: 11 };
        assert!(cursor.valid(&j));
        j.LowestValidUsn = 12;
        assert!(!cursor.valid(&j));
        j.LowestValidUsn = 0;
        j.UsnJournalID = 5;
        assert!(!cursor.valid(&j));
        j.UsnJournalID = 4;
        j.NextUsn = 10;
        assert!(!cursor.valid(&j));
        let mut b = [0u8; 64];
        b[0] = 64;
        b[4] = 2;
        assert!(records(&b, |_, _| {}).is_ok());
        assert!(records(&b[..60], |_, _| {}).is_err());
        for (i, v) in [(0, 0), (4, 3), (56, 2)] {
            let mut bad = b;
            bad[i] = v;
            assert!(records(&bad, |_, _| panic!()).is_err())
        }
    }

    fn image() -> Image {
        Image {
            digest: [0; 32],
            path: PathBuf::new(),
        }
    }
    #[test]
    #[ignore = "requires explicit opt-in to volume-wide nameless USN reads"]
    fn reopen_process() -> Result<()> {
        const CHILD: &str = "WUMODE_USN_REOPEN_FIXTURE";
        if let Some(value) = crate::names::env_var_os(CHILD, "WITCHUP_USN_REOPEN_FIXTURE") {
            let base = PathBuf::from(value);
            let state = base.join("state");
            let root = base.join("root");
            crate::store::recover(&state)?;
            let g = Grant::local(&root, &[], false)?.quick()?.allow_journal();
            let s = scan(&state, &image(), &g, |_| {})?;
            let expected = crate::names::env_var("WUMODE_USN_DIRS", "WITCHUP_USN_DIRS")?.parse::<usize>()?;
            assert_eq!(s.journal_directories, Some(expected));
            assert_eq!(
                crate::history(&state)?[0].journal_directories,
                Some(expected)
            );
            assert_eq!(s.excluded, 1);
            let full = base.join("fresh");
            fs::create_dir_all(&full)?;
            let reference = scan(
                &full,
                &image(),
                &Grant::local(&root, &[], false)?.quick()?,
                |_| {},
            )?;
            assert!(reference.journal_directories.is_none());
            let rows = |dir: &Path, id: i64| -> Result<Vec<(String, u64)>> {
                let db = inventory(dir)?;
                let mut stmt =
                    db.prepare("SELECT path,bytes FROM entries WHERE run=? ORDER BY path")?;
                Ok(stmt
                    .query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))?
                    .collect::<rusqlite::Result<_>>()?)
            };
            assert_eq!(rows(&state, s.id)?, rows(&full, reference.id)?);
            return Ok(());
        }
        let tmp = tempfile::tempdir()?;
        let base = tmp.path();
        let state = base.join("state");
        let root = base.join("root");
        fs::create_dir(&state)?;
        fs::create_dir(&root)?;
        for child in ["a", "b", ".ssh"] {
            fs::create_dir(root.join(child))?;
        }
        fs::write(root.join(".ssh/private"), "hidden")?;
        fs::write(root.join("a/测试.txt"), "before")?;
        fs::hard_link(root.join("a/测试.txt"), root.join("b/second"))?;
        let run = |dirs: usize| -> Result<()> {
            assert!(
                std::process::Command::new(std::env::current_exe()?)
                    .args([
                        "--ignored",
                        "--exact",
                        "scan::journal::tests::reopen_process",
                        "--nocapture"
                    ])
                    .env(CHILD, base)
                    .env("WUMODE_USN_DIRS", dirs.to_string())
                    .status()?
                    .success()
            );
            Ok(())
        };
        run(3)?;
        run(0)?;
        fs::write(root.join("b/second"), "another size")?;
        run(2)?;
        fs::create_dir(root.join("new"))?;
        fs::rename(root.join("a"), root.join("new/moved"))?;
        fs::remove_file(root.join("b/second"))?;
        fs::remove_dir(root.join("b"))?;
        run(3)?;
        let grant =
            || -> Result<Grant> { Ok(Grant::local(&root, &[], false)?.quick()?.allow_journal()) };
        let g = grant()?;
        let before = crate::history(&state)?[0].id;
        assert!(
            scan(&state, &image(), &g, |s| if s.files > 0 {
                g.revoke()
            })
            .is_err()
        );
        assert!(
            crate::history(&state)?
                .iter()
                .any(|s| s.id == before && s.available)
        );
        run(0)?;
        // Simulate journal replacement without touching the actual volume.
        {
            let idx = inventory(&state)?;
            let id = crate::history(&state)?[0].id;
            let data: Vec<u8> =
                idx.query_row("SELECT data FROM quick_journal WHERE run=?", [id], |r| {
                    r.get(0)
                })?;
            let mut snapshot = decode(&data)?;
            snapshot.cursor.id ^= 1;
            let data = encode(&snapshot)?;
            let tag = crate::coordinator::local_data(
                seal_key(&grant()?, id)?,
                &Sha256::digest(&data),
                true,
            )?;
            idx.execute(
                "UPDATE quick_journal SET data=?,digest=? WHERE run=?",
                params![data, tag, id],
            )?;
        }
        run(3)?;
        inventory(&state)?.execute("UPDATE quick_journal SET data=x'00'", [])?;
        run(3)?;
        let narrower = Grant::local(&root, &[root.join("new")], false)?
            .quick()?
            .allow_journal();
        let s = scan(&state, &image(), &narrower, |_| {})?;
        assert_eq!((s.journal_directories, s.files), (Some(1), 0));
        Ok(())
    }
}
