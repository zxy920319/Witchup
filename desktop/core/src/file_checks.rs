use crate::Result;
#[cfg(test)]
use std::{
    fs::{self, File},
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
};
use std::{io, os::windows::ffi::OsStrExt, path::Path};
use windows_sys::Win32::Foundation::{ERROR_HANDLE_EOF, GetLastError, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::*;
#[cfg(test)]
use windows_sys::Win32::System::{
    IO::DeviceIoControl, Ioctl::FSCTL_SET_REPARSE_POINT, SystemServices::IO_REPARSE_TAG_MOUNT_POINT,
};

fn wide(p: &Path) -> Vec<u16> {
    p.as_os_str().encode_wide().chain([0]).collect()
}
pub(crate) fn single_stream(path: &Path) -> Result<()> {
    check_streams(path, false)
}

// Uninstalling a manifest-verified file also removes its Windows download
// provenance. Do not strip the marker or accept other named streams.
pub(crate) fn check_streams(path: &Path, package: bool) -> Result<()> {
    let mut data = WIN32_FIND_STREAM_DATA::default();
    unsafe {
        let h = FindFirstStreamW(
            wide(path).as_ptr(),
            FindStreamInfoStandard,
            &mut data as *mut _ as _,
            0,
        );
        if h == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error().into());
        }
        let default = data
            .cStreamName
            .starts_with(&[58, 58, 36, 68, 65, 84, 65, 0]);
        let mut more = FindNextStreamW(h, &mut data as *mut _ as _);
        if more != 0 && package && data.StreamSize <= 4096
            && data.cStreamName.starts_with(&wide(Path::new(":Zone.Identifier:$DATA")))
        {
            more = FindNextStreamW(h, &mut data as *mut _ as _);
        }
        let only = more == 0 && GetLastError() == ERROR_HANDLE_EOF;
        FindClose(h);
        if !default || !only {
            return Err("unsupported streams".into());
        }
    }
    Ok(())
}

// The source of a junction must be a new, empty directory. Use a mount-point
// reparse buffer directly; no command interpreter or fallback with more rights.
#[cfg(test)]
pub(crate) fn junction(path: &Path, target: &Path) -> Result<()> {
    let canonical = fs::canonicalize(target)?;
    let display = canonical
        .to_str()
        .ok_or("non-unicode")?
        .strip_prefix(r"\\?\")
        .ok_or("expected local target")?;
    if display.as_bytes().get(1) != Some(&b':') {
        return Err("only local fixture".into());
    }
    let nt: Vec<_> = format!(r"\??\{display}").encode_utf16().collect();
    let label: Vec<_> = display.encode_utf16().collect();
    let total = 8 + 2 * (nt.len() + label.len() + 2);
    if total > 16376 {
        return Err("target too long".into());
    }
    let mut buffer = IO_REPARSE_TAG_MOUNT_POINT.to_le_bytes().to_vec();
    for word in [
        total,
        0,
        0,
        nt.len() * 2,
        (nt.len() + 1) * 2,
        label.len() * 2,
    ] {
        buffer.extend_from_slice(&(word as u16).to_le_bytes())
    }
    for word in nt.into_iter().chain([0]).chain(label).chain([0]) {
        buffer.extend_from_slice(&word.to_le_bytes())
    }
    fs::create_dir(path)?;
    let dir = File::options()
        .write(true)
        .share_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)?;
    let mut written = 0;
    if unsafe {
        DeviceIoControl(
            dir.as_raw_handle(),
            FSCTL_SET_REPARSE_POINT,
            buffer.as_ptr().cast(),
            buffer.len() as u32,
            std::ptr::null_mut(),
            0,
            &mut written,
            std::ptr::null_mut(),
        )
    } == 0
    {
        return Err(io::Error::last_os_error().into());
    }
    drop(dir);
    if fs::canonicalize(path)? != canonical {
        return Err("junction verification".into());
    }
    Ok(())
}
