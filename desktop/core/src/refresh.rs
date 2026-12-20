//! Ephemeral continuity for a single authorized baseline + reconciliation.
//! No volume handles, journal enumeration, recursive watches or stored names.
use std::{
    collections::HashMap,
    fs::File,
    os::windows::{ffi::OsStrExt, fs::MetadataExt, io::AsRawHandle},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{HANDLE, INVALID_HANDLE_VALUE, WAIT_TIMEOUT},
    Storage::FileSystem::*,
    System::{
        IO::DeviceIoControl, Ioctl::FSCTL_READ_FILE_USN_DATA, Threading::WaitForSingleObject,
    },
};

struct Watch(HANDLE);
impl Drop for Watch {
    fn drop(&mut self) {
        unsafe {
            FindCloseChangeNotification(self.0);
        }
    }
}
#[derive(Eq, PartialEq)]
pub(crate) struct Stamp {
    volume: u64,
    id: [u8; 16],
    length: u64,
    write: i64,
    change: i64,
    attributes: u32,
    usn: i64,
}

fn usn(record: &[u8]) -> Option<i64> {
    let length = u32::from_le_bytes(record.get(..4)?.try_into().ok()?) as usize;
    let version = u16::from_le_bytes(record.get(4..6)?.try_into().ok()?);
    if version != 2 || length < 60 || length > record.len() {
        return None;
    }
    let n = i64::from_le_bytes(record.get(24..32)?.try_into().ok()?);
    (n > 0).then_some(n)
}
pub(crate) fn stamp(f: &File) -> Option<Stamp> {
    let h = f.as_raw_handle();
    let mut id = FILE_ID_INFO::default();
    let mut basic = FILE_BASIC_INFO::default();
    let mut record = [0u8; 1024];
    let mut returned = 0;
    unsafe {
        if GetFileInformationByHandleEx(
            h,
            FileIdInfo,
            std::ptr::from_mut(&mut id).cast(),
            size_of_val(&id) as u32,
        ) == 0
            || GetFileInformationByHandleEx(
                h,
                FileBasicInfo,
                std::ptr::from_mut(&mut basic).cast(),
                size_of_val(&basic) as u32,
            ) == 0
            || DeviceIoControl(
                h,
                FSCTL_READ_FILE_USN_DATA,
                std::ptr::null(),
                0,
                record.as_mut_ptr().cast(),
                record.len() as u32,
                &mut returned,
                std::ptr::null_mut(),
            ) == 0
        {
            return None;
        }
    }
    Some(Stamp {
        volume: id.VolumeSerialNumber,
        id: id.FileId.Identifier,
        length: f.metadata().ok()?.file_size(),
        write: basic.LastWriteTime,
        change: basic.ChangeTime,
        attributes: basic.FileAttributes,
        usn: usn(record.get(..returned as usize)?)?,
    })
}

#[derive(Clone, Copy)]
pub(crate) struct Verified {
    pub digest: [u8; 32],
    pub logical: u64,
    pub allocated: Option<u64>,
}
pub(crate) struct Refresh {
    start: Instant,
    watches: HashMap<PathBuf, Watch>,
    files: HashMap<PathBuf, (Stamp, Verified)>,
    reviewing: bool,
}
impl Refresh {
    pub fn new() -> Self {
        Self {
            start: Instant::now(),
            watches: HashMap::new(),
            files: HashMap::new(),
            reviewing: false,
        }
    }
    pub fn reviewing(&self) -> bool {
        self.reviewing
    }
    pub fn review(&mut self) {
        self.reviewing = true
    }
    pub fn watch(&mut self, parent: &Path) {
        if self.reviewing || self.watches.len() >= 256 {
            return;
        }
        let path: Vec<_> = parent.as_os_str().encode_wide().chain([0]).collect();
        // Signals only. Never subscribe to the subtree below an excluded child.
        let h = unsafe {
            FindFirstChangeNotificationW(
                path.as_ptr(),
                0,
                FILE_NOTIFY_CHANGE_FILE_NAME
                    | FILE_NOTIFY_CHANGE_DIR_NAME
                    | FILE_NOTIFY_CHANGE_ATTRIBUTES
                    | FILE_NOTIFY_CHANGE_SIZE
                    | FILE_NOTIFY_CHANGE_LAST_WRITE
                    | FILE_NOTIFY_CHANGE_SECURITY
                    | FILE_NOTIFY_CHANGE_CREATION,
            )
        };
        if h != INVALID_HANDLE_VALUE {
            self.watches.insert(parent.to_owned(), Watch(h));
        }
    }
    pub fn guard(&mut self, path: &Path) -> std::io::Result<()> {
        if !self.watches.contains_key(path) {
            self.watch(path);
        }
        if !self.watches.contains_key(path) {
            return Err(std::io::Error::other("change signal unavailable"));
        }
        Ok(())
    }
    // Directory notification handles conflict with an exclusive rename.
    // Verify their signals before releasing just the selected subtree.
    pub fn release_tree(&mut self, src: &Path) -> std::io::Result<()> {
        if !self.unchanged() {
            return Err(std::io::Error::other("tree changed"));
        }
        self.watches.retain(|p, _| !p.starts_with(src));
        Ok(())
    }
    pub fn unchanged(&self) -> bool {
        !self.watches.is_empty()
            && self
                .watches
                .values()
                .all(|w| unsafe { WaitForSingleObject(w.0, 0) } == WAIT_TIMEOUT)
    }
    pub fn observe(&mut self, path: &Path, f: &File) -> (Option<Stamp>, Option<Verified>) {
        let Some(current) = stamp(f) else {
            return (None, None);
        };
        let digest = if self.reviewing && self.start.elapsed() < Duration::from_secs(60) {
            self.files
                .remove(path)
                .filter(|(old, _)| old == &current)
                .filter(|_| {
                    path.parent()
                        .and_then(|p| self.watches.get(p))
                        .is_some_and(|w| unsafe { WaitForSingleObject(w.0, 0) } == WAIT_TIMEOUT)
                })
                .map(|(_, d)| d)
        } else {
            None
        };
        (Some(current), digest)
    }
    pub fn remember(&mut self, path: PathBuf, key: Stamp, value: Verified) {
        if !self.reviewing && self.files.len() < 32768 && path.as_os_str().len() <= 1024 {
            self.files.insert(path, (key, value));
        }
    }
}
#[test]
fn rejects_missing_truncated_or_unknown_usn() {
    let mut sample = [0u8; 64];
    sample[0] = 64;
    sample[4] = 2;
    assert_eq!(usn(&sample), None);
    sample[24] = 9;
    assert_eq!(usn(&sample), Some(9));
    assert_eq!(usn(&sample[..63]), None);
    sample[4] = 3;
    assert_eq!(usn(&sample), None);
}
#[test]
fn dirty_missing_or_expired_watch_requires_rehash() -> crate::Result<()> {
    let root = tempfile::tempdir()?;
    let path = root.path().join("stable");
    std::fs::write(&path, b"stable")?;
    let file = crate::scan::open(&path, false)?;
    for reason in ["expired", "missing", "dirty"] {
        let mut refresh = Refresh::new();
        if reason != "missing" {
            refresh.watch(root.path());
        }
        let saved = stamp(&file).ok_or("NTFS journal required for this fixture")?;
        refresh.remember(
            path.clone(),
            saved,
            Verified {
                digest: [7; 32],
                logical: 6,
                allocated: None,
            },
        );
        refresh.review();
        match reason {
            "expired" => refresh.start -= Duration::from_secs(61),
            "dirty" => {
                std::fs::write(root.path().join("sibling"), b"new")?;
                assert_eq!(
                    unsafe { WaitForSingleObject(refresh.watches[root.path()].0, 2000) },
                    0
                );
            }
            _ => {}
        }
        assert!(refresh.observe(&path, &file).1.is_none());
    }
    Ok(())
}
