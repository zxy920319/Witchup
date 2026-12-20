//! Optional single-volume metadata index. Directory traversal, authorization,
//! database ownership and all exclusions stay in the ordinary process.
use super::*;
use std::collections::HashSet;
use std::time::Instant;
use windows_sys::Win32::System::Ioctl::USN_JOURNAL_DATA_V0;
mod layout;
mod transport;
pub(super) use layout::Table;

#[derive(Clone)]
pub(super) struct Request {
    image: [u8; 32],
    cert: [u8; 32],
    unused: Arc<AtomicBool>,
}
impl Request {
    pub(super) fn take(&self) -> bool {
        self.unused.swap(false, Ordering::SeqCst)
    }
}
impl Grant {
    /// Called only after an explicit one-scan native confirmation.
    pub fn allow_mft(mut self, image: [u8; 32], cert: [u8; 32]) -> Result<Self> {
        if !self.quick
            || self.hash
            || self.collection.is_some()
            || !self.extra.is_empty()
            || self.root.parent().is_some()
            || self.journal
            || cert == [0; 32]
            || image == [0; 32]
        {
            return Err("single quick drive required".into());
        }
        self.mft = Some(Request {
            image,
            cert,
            unused: Arc::new(AtomicBool::new(true)),
        });
        Ok(self)
    }
}
impl Table {
    // MFT reads are not atomic. A write through any hard link means every
    // containing directory must be listed under the current user token.
    fn changed(
        &self,
        g: &Grant,
        from: &USN_JOURNAL_DATA_V0,
    ) -> Result<(HashSet<u64>, USN_JOURNAL_DATA_V0)> {
        let mut files = HashSet::new();
        let mut dirs = HashSet::new();
        let end = journal::changes(g, from, |file, parent| {
            files.insert(file);
            dirs.insert(parent);
            dirs.insert(file);
        })?;
        if !files.is_empty() {
            for (&parent, rows) in &self.dirs {
                g.check()?;
                if rows.iter().any(|e| files.contains(&e.id)) {
                    dirs.insert(parent);
                }
            }
        }
        dirs.retain(|d| self.dirs.contains_key(d) && !self.retry.contains(d));
        Ok((dirs, end))
    }
    fn reconcile(&mut self, g: &Grant, from: &USN_JOURNAL_DATA_V0) -> Result<USN_JOURNAL_DATA_V0> {
        let (dirty, end) = self.changed(g, from)?;
        self.retry.extend(dirty);
        Ok(end)
    }

    pub(super) fn children(&self, pin: &File) -> Option<&[layout::Entry]> {
        let id = journal::identity(pin).ok()?;
        self.children_by_id(id)
    }
    pub(super) fn children_by_id(&self, id: u64) -> Option<&[layout::Entry]> {
        if self.retry.contains(&id) {
            return None;
        }
        let rows = self.dirs.get(&id)?;
        self.used.fetch_add(1, Ordering::Relaxed);
        Some(rows.as_slice())
    }
}
// A volume without a journal can still provide an invalidation signal
// for the duration of a single scan. No names or events are delivered.
enum Monitor {
    Journal(USN_JOURNAL_DATA_V0),
    Signal(windows_sys::Win32::Foundation::HANDLE),
}
impl Drop for Monitor {
    fn drop(&mut self) {
        if let Self::Signal(h) = self {
            unsafe {
                FindCloseChangeNotification(*h);
            }
        }
    }
}
impl Monitor {
    fn start(g: &Grant) -> Result<Self> {
        use std::os::windows::ffi::OsStrExt;
        if let Ok(j) = journal::query(g.pins.last().ok_or("no root")?) {
            return Ok(Self::Journal(j));
        }
        let wide: Vec<_> = g.root.as_os_str().encode_wide().chain([0]).collect();
        let h = unsafe {
            FindFirstChangeNotificationW(
                wide.as_ptr(),
                1,
                FILE_NOTIFY_CHANGE_FILE_NAME
                    | FILE_NOTIFY_CHANGE_DIR_NAME
                    | FILE_NOTIFY_CHANGE_SIZE
                    | FILE_NOTIFY_CHANGE_LAST_WRITE
                    | FILE_NOTIFY_CHANGE_SECURITY
                    | FILE_NOTIFY_CHANGE_ATTRIBUTES
                    | FILE_NOTIFY_CHANGE_CREATION,
            )
        };
        if h == windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE {
            return Err("no live change signal".into());
        }
        Ok(Self::Signal(h))
    }
    fn reconcile(&mut self, g: &Grant, t: &mut Table) -> Result<()> {
        if let Self::Journal(cursor) = self {
            *cursor = t.reconcile(g, cursor)?;
        }
        Ok(())
    }
    fn valid(&self, g: &Grant, t: &Table) -> bool {
        match self {
            Self::Signal(h) => unsafe {
                windows_sys::Win32::System::Threading::WaitForSingleObject(*h, 0)
                    == windows_sys::Win32::Foundation::WAIT_TIMEOUT
            },
            Self::Journal(j) => t.changed(g, j).is_ok_and(|(dirty, _)| dirty.is_empty()),
        }
    }
}
fn load(g: &Grant) -> Result<(Grant, Monitor)> {
    let request = g.mft.as_ref().ok_or("missing request")?;
    let path = std::env::current_exe()?.with_file_name("WuMode-MFT.exe");
    let _parents = local_directory(path.parent().ok_or("missing parent")?)?;
    let _pin = open(&path, false)?;
    crate::tools::package::signed_worker(&path, request.image, request.cert)?;
    let letter = g.capacity()?.0;
    let mut end = Monitor::start(g)?;
    let (mut table, _) = transport::receive(g, &path, letter)?;
    end.reconcile(g, &mut table)?;
    let mut scoped = g.clone();
    scoped.layout = Some(Arc::new(table));
    Ok((scoped, end))
}
pub(super) fn index(
    g: &Grant,
    tx: &rusqlite::Transaction<'_>,
    s: &mut Summary,
    mut progress: impl FnMut(&Summary),
) -> Result<()> {
    if let Ok((scoped, end)) = load(g) {
        tx.execute_batch("SAVEPOINT mft_walk")?;
        let mut candidate = s.clone();
        let result = if matches!(&end, Monitor::Journal(_))
            && journal::try_index(&scoped, tx, &mut candidate, None, None, &mut progress)?
        {
            Ok(())
        } else {
            if let Some(table) = &scoped.layout {
                table.used.store(0, Ordering::Relaxed);
            }
            quick::index(&scoped, tx, &mut candidate, &mut progress)
        };
        if result.is_ok()
            && scoped.check_root().is_ok()
            && let Some(table) = &scoped.layout
            && end.valid(g, table)
        {
            candidate.mft_directories = Some(table.used.load(Ordering::Relaxed));
            tx.execute_batch("RELEASE mft_walk")?;
            *s = candidate;
            return Ok(());
        }
        tx.execute_batch("ROLLBACK TO mft_walk; RELEASE mft_walk")?;
    }
    g.check_root()?;
    s.mft_directories = Some(0);
    quick::index(g, tx, s, progress)
}

fn compare(letter: char) -> Result<()> {
    let g = Grant::local(Path::new(&format!("{letter}:\\")), &[], false)?.quick()?;
    let exe = std::env::current_exe()?;
    let _pin = open(&exe, false)?;
    let mut monitor = Monitor::start(&g)?;
    let (mut table, read) = transport::receive(&g, &exe, letter)?;
    let start = Instant::now();
    monitor.reconcile(&g, &mut table)?;
    let read = read + start.elapsed();
    println!(
        "entries={} mapped_dirs={} retry_dirs={} stream_versions={:?}",
        table.count,
        table.dirs.len(),
        table.retry.len(),
        table.versions
    );
    let mut accelerated = g.clone();
    accelerated.layout = Some(Arc::new(table));
    let now = Instant::now();
    let a = quick::measure(&accelerated)?;
    let indexed = now.elapsed();
    println!(
        "used_dirs={}",
        accelerated
            .layout
            .as_ref()
            .unwrap()
            .used
            .load(Ordering::Relaxed)
    );
    let now = Instant::now();
    let b = quick::measure(&g)?;
    let ordinary = now.elapsed();
    println!(
        "layout_ms={} walk_ms={} ordinary_ms={} files={} errors={} links={} offline={} equal={}",
        read.as_millis(),
        indexed.as_millis(),
        ordinary.as_millis(),
        a.0.len(),
        a.1,
        a.2,
        a.3,
        a == b
    );
    let stable = monitor.valid(&g, accelerated.layout.as_ref().unwrap());
    println!("stable={stable}");
    let missing =
        a.0.iter()
            .filter(|(k, _)| b.0.binary_search_by_key(k, |x| x.0).is_err())
            .count();
    let resized =
        a.0.iter()
            .filter(|(k, size)| {
                b.0.binary_search_by_key(k, |x| x.0)
                    .is_ok_and(|i| b.0[i].1 != *size)
            })
            .count();
    println!(
        "ordinary_files={} ordinary_errors={} ordinary_links={} ordinary_offline={} only_mft={} resized={}",
        b.0.len(),
        b.1,
        b.2,
        b.3,
        missing,
        resized
    );
    if !stable {
        return Err("volume changed during comparison".into());
    }
    if a != b {
        return Err("inventory mismatch".into());
    }
    Ok(())
}
pub fn main_entry() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let drive = args
        .get(1)
        .filter(|s| s.len() == 1)
        .and_then(|s| s.chars().next())
        .filter(char::is_ascii_uppercase)
        .ok_or("drive required")?;
    match args.as_slice() {
        [mode, _] if mode == "--compare" => compare(drive),
        [mode, _, pid, serial] if mode == "--serve" => {
            transport::serve(drive, pid.parse()?, serial.parse()?)
        }
        _ => Err("invalid mode".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn denied_scope_fallback_and_empty_size() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let data = root.join("open.txt");
        fs::write(&data, b"length")?;
        assert_eq!(quick::check_empty(&data), 6);
        fs::create_dir(root.join(".ssh"))?;
        fs::write(root.join(".ssh/hidden"), b"private")?;
        let g = Grant::local(root, &[], false)?.quick()?;
        assert!(g.clone().allow_mft([1; 32], [2; 32]).is_err());
        let child = root.join("nested");
        fs::create_dir(&child)?;
        fs::write(child.join("child.bin"), b"abc")?;
        fs::write(child.join(".env"), b"hidden")?;
        let ordinary = quick::measure(&g)?;
        assert_eq!(ordinary.0.len(), 2);
        let id = journal::identity(&open(&child, true)?)?;
        let mut indexed = g.clone();
        let mut good = Table::default();
        good.dirs.insert(
            id,
            vec![
                layout::Entry {
                    name: "child.bin".into(),
                    id: 61,
                    attr: 0,
                    bytes: 3,
                },
                layout::Entry {
                    name: ".env".into(),
                    id: 62,
                    attr: 0,
                    bytes: 6,
                },
            ],
        );
        indexed.layout = Some(Arc::new(good));
        assert_eq!(quick::measure(&indexed)?, ordinary);
        assert_eq!(indexed.layout.unwrap().used.load(Ordering::Relaxed), 1);
        let mut fallback = g.clone();
        let mut table = Table::default();
        table.dirs.insert(id, Vec::new());
        table.retry.insert(id);
        fallback.layout = Some(Arc::new(table));
        assert_eq!(quick::measure(&fallback)?, ordinary);
        // An already consumed authorization must not issue another UAC
        // request. The ordinary path still publishes an accurate inventory.
        let mut consumed = g.clone();
        consumed.mft = Some(Request {
            image: [1; 32],
            cert: [2; 32],
            unused: Arc::new(AtomicBool::new(false)),
        });
        let state = tempfile::tempdir()?;
        let image = Image {
            path: PathBuf::new(),
            digest: [0; 32],
        };
        let summary = scan(state.path(), &image, &consumed, |_| {})?;
        assert_eq!(
            (summary.mft_directories, summary.files, summary.bytes),
            (Some(0), 2, 9)
        );
        assert_eq!(crate::history(state.path())?[0].mft_directories, Some(0));
        fallback.revoke();
        assert!(quick::measure(&fallback).is_err());
        Ok(())
    }
}
