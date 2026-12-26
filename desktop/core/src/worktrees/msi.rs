//! Read MSI tables only. No installation session, custom action or external tool.
use super::*;
use std::ptr::{null, null_mut};
use windows_sys::Win32::System::ApplicationInstallationAndServicing::*;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
#[derive(Default)]
struct Handle(MSIHANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        if self.0 != 0 {
            unsafe {
                MsiCloseHandle(self.0);
            }
        }
    }
}
fn ok(rc: u32) -> Option<()> {
    (rc == 0).then_some(())
}

impl Handle {
    fn query(&self, sql: &str) -> Option<Vec<Self>> {
        let mut view = Self::default();
        let mut rows = vec![];
        unsafe {
            ok(MsiDatabaseOpenViewW(
                self.0,
                wide(sql).as_ptr(),
                &mut view.0,
            ))?;
            ok(MsiViewExecute(view.0, 0))?;
            loop {
                let mut row = Self::default();
                match MsiViewFetch(view.0, &mut row.0) {
                    259 => return Some(rows), // ERROR_NO_MORE_ITEMS
                    0 if rows.len() < 4096 => rows.push(row),
                    _ => return None,
                }
            }
        }
    }
    fn text(&self, i: u32) -> Option<String> {
        let mut data = [0; 512];
        let mut n = data.len() as u32;
        ok(unsafe { MsiRecordGetStringW(self.0, i, data.as_mut_ptr(), &mut n) })?;
        String::from_utf16(&data[..n as usize]).ok()
    }
    fn platform(&self) -> Option<&'static str> {
        let mut info = Self::default();
        let mut data = [0; 128];
        let mut n = data.len() as u32;
        unsafe {
            ok(MsiGetSummaryInformationW(self.0, null(), 0, &mut info.0))?;
            ok(MsiSummaryInfoGetPropertyW(
                info.0,
                7,
                &mut 0,
                null_mut(),
                null_mut(),
                data.as_mut_ptr(),
                &mut n,
            ))?;
        }
        match String::from_utf16(&data[..n as usize])
            .ok()?
            .split(';')
            .next()?
        {
            "x64" => Some("x64"),
            "Intel" => Some("x86"),
            "Arm64" | "ARM64" => Some("arm64"),
            _ => None,
        }
    }
}

pub(super) struct Package {
    db: Handle,
    pub family: Family,
    pub version: Version,
}
impl Package {
    pub fn read(path: &Path) -> Option<Self> {
        let mut db = Handle::default();
        ok(unsafe { MsiOpenDatabaseW(wide(&display(path)).as_ptr(), null(), &mut db.0) })?;
        let properties = db
            .query("SELECT * FROM Property")?
            .iter()
            .map(|r| Some((r.text(1)?, r.text(2)?)))
            .collect::<Option<BTreeMap<_, _>>>()?;
        let prop = |k: &str| properties.get(k).map(String::as_str);
        let (family, version) = classify(
            name(path),
            prop("ProductName")?,
            prop("UpgradeCode")?,
            db.platform()?,
            prop("ProductVersion")?,
        )?;
        // Do not count packages relying on loose files as rollback copies.
        let media = db.query("SELECT `Cabinet` FROM Media")?;
        if media.is_empty()
            || !media
                .iter()
                .all(|r| r.text(1).is_some_and(|s| s.starts_with('#') && s.len() > 1))
        {
            return None;
        }
        Some(Self {
            db,
            family,
            version,
        })
    }

    // Only candidates enumerated on disk are opened. File-table names are
    // comparison strings, never path components supplied to the filesystem.
    pub fn companion(&self, path: &Path, size: u64) -> Option<()> {
        let rows = self.db.query("SELECT * FROM File")?;
        let mut hits = rows.iter().filter(|r| {
            r.text(3)
                .is_some_and(|n| n.rsplit('|').next() == Some(name(path)))
        });
        let row = hits.next()?;
        if hits.next().is_some() || unsafe { MsiRecordGetInteger(row.0, 4) } as u64 != size {
            return None;
        }
        let path = wide(&display(path));
        let version = row.text(5)?;
        if !version.is_empty() {
            let mut data = [0; 64];
            let mut n = data.len() as u32;
            ok(unsafe {
                MsiGetFileVersionW(
                    path.as_ptr(),
                    data.as_mut_ptr(),
                    &mut n,
                    null_mut(),
                    null_mut(),
                )
            })?;
            return (String::from_utf16(&data[..n as usize]).ok()? == version).then_some(());
        }
        let id = row.text(1)?;
        let hashes = self.db.query("SELECT * FROM MsiFileHash")?;
        let expected = hashes.iter().find(|r| r.text(1).as_ref() == Some(&id))?;
        let mut actual = MSIFILEHASHINFO {
            dwFileHashInfoSize: std::mem::size_of::<MSIFILEHASHINFO>() as u32,
            ..Default::default()
        };
        ok(unsafe { MsiGetFileHashW(path.as_ptr(), 0, &mut actual) })?;
        (actual.dwData
            == std::array::from_fn(
                |i| unsafe { MsiRecordGetInteger(expected.0, i as u32 + 3) } as u32
            ))
        .then_some(())
    }
}

#[cfg(test)]
pub(super) fn fixture(path: &Path, version: &str) {
    let mut db = Handle::default();
    unsafe {
        assert_eq!(
            MsiOpenDatabaseW(
                wide(&display(path)).as_ptr(),
                3usize as *const u16,
                &mut db.0
            ),
            0
        );
        let mut info = Handle::default();
        assert_eq!(MsiGetSummaryInformationW(db.0, null(), 1, &mut info.0), 0);
        assert_eq!(
            MsiSummaryInfoSetPropertyW(info.0, 7, 30, 0, null_mut(), wide("x64;1033").as_ptr()),
            0
        );
        assert_eq!(MsiSummaryInfoPersist(info.0), 0);
    }
    for sql in [
        "CREATE TABLE `Property` (`Property` CHAR(72) NOT NULL, `Value` CHAR(255) NOT NULL PRIMARY KEY `Property`)",
        "INSERT INTO `Property` (`Property`, `Value`) VALUES ('ProductName', 'Demo')",
        "INSERT INTO `Property` (`Property`, `Value`) VALUES ('UpgradeCode', '{11111111-2222-3333-4444-555555555555}')",
        &format!(
            "INSERT INTO `Property` (`Property`, `Value`) VALUES ('ProductVersion', '{version}')"
        ),
        "CREATE TABLE `Media` (`DiskId` SHORT NOT NULL, `Cabinet` CHAR(72) PRIMARY KEY `DiskId`)",
        "INSERT INTO `Media` (`DiskId`, `Cabinet`) VALUES (1, '#cab')",
    ] {
        let mut view = Handle::default();
        unsafe {
            assert_eq!(
                MsiDatabaseOpenViewW(db.0, wide(sql).as_ptr(), &mut view.0),
                0,
                "{sql}"
            );
            assert_eq!(MsiViewExecute(view.0, 0), 0, "{sql}");
        }
    }
    assert_eq!(unsafe { MsiDatabaseCommit(db.0) }, 0);
}
