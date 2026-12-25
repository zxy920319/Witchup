//! One outbound byte stream. The elevated process accepts no paths, commands,
//! file handles or output filenames from its peer.
use super::*;
use std::io::{Read, Write};
use std::os::windows::{ffi::OsStrExt, io::FromRawHandle};
use std::time::{Duration, Instant};
use windows_sys::Win32::{
    Foundation::*,
    System::{Pipes::*, Threading::*},
    UI::{Shell::*, WindowsAndMessaging::*},
};

fn wide(s: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain([0]).collect()
}
fn pipe_name(pid: u32) -> String {
    format!(r"\\.\pipe\WuMode-MFT-v1-{pid}")
}
fn file(h: HANDLE) -> Result<File> {
    if h.is_null() || h == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error().into());
    }
    Ok(unsafe { File::from_raw_handle(h) })
}
fn sibling(pid: u32) -> Result<PathBuf> {
    let process = file(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) })?;
    let mut name = vec![0u16; 32768];
    let mut n = name.len() as u32;
    if unsafe { QueryFullProcessImageNameW(process.as_raw_handle(), 0, name.as_mut_ptr(), &mut n) }
        == 0
    {
        return Err("unknown peer".into());
    }
    Ok(PathBuf::from(String::from_utf16(&name[..n as usize])?))
}
fn check_host(pid: u32) -> Result<()> {
    let own = std::env::current_exe()?;
    let peer = sibling(pid)?;
    if peer == own {
        return Ok(());
    } // The built-in, aggregate-only comparison.
    if peer != own.with_file_name("WuMode.exe") {
        return Err("unexpected host".into());
    }
    let hex = crate::compat_option_env!("WUMODE_WORKER_CERT_SHA256", "WITCHUP_WORKER_CERT_SHA256").ok_or("unsigned host")?;
    if hex.len() != 64 || !hex.is_ascii() {
        return Err("invalid pin".into());
    }
    let mut cert = [0; 32];
    for (out, pair) in cert.iter_mut().zip(hex.as_bytes().as_chunks::<2>().0) {
        *out = u8::from_str_radix(std::str::from_utf8(pair)?, 16)?;
    }
    let _parents = local_directory(peer.parent().ok_or("missing host parent")?)?;
    let host = open(&peer, false)?;
    if links(&host)? != 1 || cert == [0; 32] {
        return Err("invalid host".into());
    }
    crate::tools::package::verify_pinned_signature(&peer, &host, Some(cert))?;
    Ok(())
}
pub(super) fn serve(letter: char, pid: u32, expected: u64) -> Result<()> {
    if !letter.is_ascii_uppercase() || unsafe { IsUserAnAdmin() } == 0 {
        return Err("invalid request".into());
    }
    let mut pipe = File::options()
        .access_mode(GENERIC_WRITE | FILE_READ_ATTRIBUTES)
        .security_qos_flags(SECURITY_IDENTIFICATION)
        .open(pipe_name(pid))?;
    let mut server = 0;
    if unsafe { GetNamedPipeServerProcessId(pipe.as_raw_handle(), &mut server) } == 0
        || server != pid
    {
        return Err("wrong server".into());
    }
    check_host(pid)?;
    let root = format!("{letter}:\\");
    if unsafe { GetDriveTypeW(wide(&root).as_ptr()) } != 3 {
        return Err("fixed volume required".into());
    }
    let prompt = wide(format!(
        "允许本次读取 {root} 整卷 NTFS 文件名、编号、属性与大小吗？包括私密及无访问权目录的元数据。结果通过本机管道交回 WuMode，在普通用户权限下筛选。不会读取文件正文或修改磁盘。"
    ));
    if unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            prompt.as_ptr(),
            windows_sys::w!("WuMode · MFT 只读索引"),
            MB_YESNO | MB_DEFBUTTON2 | MB_ICONWARNING | MB_SETFOREGROUND,
        )
    } != IDYES
    {
        return Err("declined".into());
    }
    let volume = File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        .open(format!(r"\\.\{letter}:"))?;
    let mut ntfs = windows_sys::Win32::System::Ioctl::NTFS_VOLUME_DATA_BUFFER::default();
    let mut got = 0;
    if unsafe {
        windows_sys::Win32::System::IO::DeviceIoControl(
            volume.as_raw_handle(),
            windows_sys::Win32::System::Ioctl::FSCTL_GET_NTFS_VOLUME_DATA,
            std::ptr::null(),
            0,
            std::ptr::from_mut(&mut ntfs).cast(),
            size_of_val(&ntfs) as u32,
            &mut got,
            std::ptr::null_mut(),
        )
    } == 0
        || got < 8
    {
        return Err(io::Error::last_os_error().into());
    }
    if ntfs.VolumeSerialNumber as u64 != expected {
        return Err("volume changed".into());
    }
    pipe.write_all(&ntfs.VolumeSerialNumber.to_le_bytes())?;
    layout::pages(&volume, |page| {
        pipe.write_all(&(page.len() as u32).to_le_bytes())?;
        pipe.write_all(page)?;
        Ok(())
    })?;
    pipe.write_all(&0u32.to_le_bytes())?;
    Ok(())
}

pub(super) fn receive(g: &Grant, exe: &Path, letter: char) -> Result<(layout::Table, Duration)> {
    g.check_root()?;
    if unsafe { IsUserAnAdmin() } != 0 {
        return Err("use a non-elevated desktop".into());
    }
    let pid = std::process::id();
    let mut pipe = file(unsafe {
        CreateNamedPipeW(
            wide(pipe_name(pid)).as_ptr(),
            PIPE_ACCESS_INBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_TYPE_BYTE | PIPE_NOWAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            0,
            layout::PAGE as u32,
            0,
            std::ptr::null(),
        )
    })?;
    let path = wide(exe);
    let mut info = FILE_ID_INFO::default();
    let root = g.pins.last().ok_or("missing pin")?;
    if unsafe {
        GetFileInformationByHandleEx(
            root.as_raw_handle(),
            FileIdInfo,
            std::ptr::from_mut(&mut info).cast(),
            size_of_val(&info) as u32,
        )
    } == 0
    {
        return Err("volume identity unavailable".into());
    }
    let args = wide(format!(
        "--serve {letter} {pid} {}",
        info.VolumeSerialNumber
    ));
    let dir = wide(exe.parent().ok_or("no parent")?);
    let mut shell = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        lpVerb: windows_sys::w!("runas"),
        lpFile: path.as_ptr(),
        lpParameters: args.as_ptr(),
        lpDirectory: dir.as_ptr(),
        nShow: SW_SHOWNORMAL,
        ..Default::default()
    };
    if unsafe { ShellExecuteExW(&mut shell) } == 0 {
        return Err("elevation unavailable".into());
    }
    let process = file(shell.hProcess)?;
    let child = unsafe { GetProcessId(process.as_raw_handle()) };
    let wait = Instant::now();
    loop {
        g.check()?;
        if unsafe { ConnectNamedPipe(pipe.as_raw_handle(), std::ptr::null_mut()) } != 0
            || io::Error::last_os_error().raw_os_error() == Some(535)
        {
            break;
        }
        if wait.elapsed() > Duration::from_secs(30)
            || unsafe { WaitForSingleObject(process.as_raw_handle(), 10) } != WAIT_TIMEOUT
        {
            return Err("helper failed".into());
        }
    }
    let mut peer = 0;
    if child == 0
        || unsafe { GetNamedPipeClientProcessId(pipe.as_raw_handle(), &mut peer) } == 0
        || child != peer
    {
        return Err("wrong helper".into());
    }
    let mut last_data = None::<Instant>;
    let mut exact = |mut out: &mut [u8]| -> Result<()> {
        while !out.is_empty() {
            g.check()?;
            if wait.elapsed() > Duration::from_secs(180) {
                return Err("helper timeout".into());
            }
            let mut available = 0;
            if unsafe {
                PeekNamedPipe(
                    pipe.as_raw_handle(),
                    std::ptr::null_mut(),
                    0,
                    std::ptr::null_mut(),
                    &mut available,
                    std::ptr::null_mut(),
                )
            } == 0
            {
                let mut status = 0;
                unsafe {
                    WaitForSingleObject(process.as_raw_handle(), 1000);
                    GetExitCodeProcess(process.as_raw_handle(), &mut status);
                }
                return Err(format!("helper stopped (status {status})").into());
            }
            if available == 0 {
                if last_data.is_some_and(|t| t.elapsed() < Duration::from_millis(5)) {
                    std::thread::yield_now()
                } else {
                    std::thread::sleep(Duration::from_millis(1));
                }
                continue;
            }
            last_data = Some(Instant::now());
            let n = out.len().min(available as usize);
            match pipe.read(&mut out[..n]) {
                Ok(0) => return Err("early EOF".into()),
                Ok(n) => out = &mut out[n..],
                Err(e) if e.raw_os_error() == Some(232) => {
                    std::thread::sleep(Duration::from_millis(1))
                }
                Err(e) => return Err(e.into()),
            }
        }
        Ok(())
    };
    let mut serial = [0; 8];
    exact(&mut serial)?;
    let start = Instant::now();
    if info.VolumeSerialNumber != u64::from_le_bytes(serial) {
        return Err("volume changed".into());
    }
    let mut table = layout::Table::default();
    let mut buf = vec![0; layout::PAGE];
    for n in 0..=layout::LIMIT {
        let mut len = [0; 4];
        exact(&mut len)?;
        let len = u32::from_le_bytes(len) as usize;
        if len == 0 && n > 0 {
            g.check_root()?;
            return Ok((table, start.elapsed()));
        }
        let bytes = buf.get_mut(..len).ok_or("oversized page")?;
        exact(bytes)?;
        table.page(bytes)?;
    }
    Err("incomplete layout".into())
}
