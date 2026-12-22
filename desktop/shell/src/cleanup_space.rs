use std::{collections::BTreeMap, os::windows::ffi::OsStrExt, path::Path};
use windows_sys::Win32::Storage::FileSystem::{
    GetDiskFreeSpaceExW, GetVolumeNameForVolumeMountPointW, GetVolumePathNameW,
};

// Read the same volume before and after the confirmed operation, even if a
// selected directory disappears. Never use a logical file size as free space.
pub(super) struct Space(BTreeMap<Vec<u16>, u64>);
fn volume(path: &Path) -> Option<Vec<u16>> {
    let path: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut mount = vec![0; 32768];
    let mut name = vec![0; 64];
    if unsafe { GetVolumePathNameW(path.as_ptr(), mount.as_mut_ptr(), mount.len() as u32) } == 0
        || unsafe {
            GetVolumeNameForVolumeMountPointW(mount.as_ptr(), name.as_mut_ptr(), name.len() as u32)
        } == 0
    {
        return None;
    }
    Some(name)
}
fn free(name: &[u16]) -> Option<u64> {
    let mut bytes = 0;
    (unsafe {
        GetDiskFreeSpaceExW(
            name.as_ptr(),
            &mut bytes,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    } != 0)
        .then_some(bytes)
}
impl Space {
    pub(super) fn start<'a>(paths: impl IntoIterator<Item = &'a Path>) -> Option<Self> {
        let mut volumes = BTreeMap::new();
        for path in paths {
            let key = volume(path)?;
            if !volumes.contains_key(&key) {
                let before = free(&key)?;
                volumes.insert(key, before);
            }
        }
        (!volumes.is_empty()).then_some(Self(volumes))
    }
    pub(super) fn delta(self) -> Option<i64> {
        self.0.into_iter().try_fold(0i64, |sum, (key, before)| {
            sum.checked_add(i64::try_from(i128::from(free(&key)?) - i128::from(before)).ok()?)
        })
    }
}
#[derive(serde::Serialize)]
pub struct Outcome<T> {
    pub(super) items: Vec<T>,
    pub(super) skipped: usize,
    pub(super) free_delta: Option<i64>,
}
#[test]
fn same_volume_counted_once() {
    let path = std::env::temp_dir();
    let sample = Space::start([path.as_path(), path.as_path()]).unwrap();
    assert_eq!(sample.0.len(), 1);
    assert!(sample.delta().is_some());
    assert!(Space::start([]).is_none());
}
