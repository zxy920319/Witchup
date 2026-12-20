//! One-way local v1 channel. A pipe connection can only read the latest
//! authorized aggregate. There is no request body or management operation.
use super::session::identity;
use crate::monitor::Local;
use serde_json::{Value, json};
use std::{
    fs::File,
    io::{Read, Write},
    os::windows::{
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    sync::Mutex,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows_sys::Win32::{
    Foundation::{ERROR_PIPE_CONNECTED, GetLastError, INVALID_HANDLE_VALUE, WAIT_TIMEOUT},
    Storage::FileSystem::{
        FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_OUTBOUND, SECURITY_SQOS_PRESENT,
    },
    System::{Pipes::*, Threading::*},
};

fn name(pid: u32) -> String {
    format!(r"\\.\pipe\witchup-summary-v1-{pid}")
}

// Only use a PID obtained from the kernel on the connected pipe. Hold the
// process open while comparing its logon, session and executable to our own.
pub(super) fn peer(file: &File, server: Option<u32>) -> Option<OwnedHandle> {
    let mut pid = 0;
    // SAFETY: the pipe stays borrowed and all output pointers reference live storage.
    unsafe {
        let ok = if server.is_some() {
            GetNamedPipeServerProcessId(file.as_raw_handle(), &mut pid)
        } else {
            GetNamedPipeClientProcessId(file.as_raw_handle(), &mut pid)
        };
        if ok == 0 || pid == 0 || server.is_some_and(|p| p != pid) {
            return None;
        }
        let raw = OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
            0,
            pid,
        );
        if raw.is_null() {
            return None;
        }
        let process = OwnedHandle::from_raw_handle(raw);
        if identity(raw).ok()? != identity(GetCurrentProcess()).ok()? {
            return None;
        }
        let mut path = vec![0u16; 32768];
        let mut len = path.len() as u32;
        if QueryFullProcessImageNameW(raw, 0, path.as_mut_ptr(), &mut len) == 0
            || WaitForSingleObject(raw, 0) != WAIT_TIMEOUT
        {
            return None;
        }
        use std::os::windows::ffi::OsStringExt;
        let path = std::ffi::OsString::from_wide(&path[..len as usize]);
        (std::env::current_exe().ok()?.as_os_str() == path).then_some(process)
    }
}

pub fn reading(monitor: &Mutex<Local>) -> Value {
    let Ok(state) = monitor.try_lock() else {
        return json!({"error":"unknown"});
    };
    let Some(id) = state.active() else {
        return json!({"error":"denied"});
    };
    let Some(r) = state.history(id).and_then(|v| v.first().cloned()) else {
        return json!({"error":"unknown"});
    };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    if now < u128::from(r.at_ms) || now - u128::from(r.at_ms) >= u128::from(r.ttl_ms) {
        return json!({"error":"stale"});
    }
    json!({"version":1,"device":"local","source":r.source,"atMs":r.at_ms,"ttlMs":r.ttl_ms,
        "cpuPercent":r.cpu_percent,"availableBytes":r.available_bytes,"totalBytes":r.total_bytes,
        "processCount":r.process_count})
}

pub fn serve(monitor: impl Fn() -> Option<Value>) {
    let wide: Vec<_> = name(std::process::id()).encode_utf16().chain([0]).collect();
    {
        // SAFETY: nul-terminated name, default security descriptor, synchronous pipe.
        let pipe = unsafe {
            let h = CreateNamedPipeW(
                wide.as_ptr(),
                PIPE_ACCESS_OUTBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE,
                PIPE_REJECT_REMOTE_CLIENTS,
                1,
                4096,
                0,
                500,
                std::ptr::null(),
            );
            if h == INVALID_HANDLE_VALUE {
                return;
            }
            File::from_raw_handle(h)
        };
        loop {
            let h = pipe.as_raw_handle();
            // SAFETY: the instance remains owned by pipe throughout this connection.
            unsafe {
                if ConnectNamedPipe(h, std::ptr::null_mut()) == 0
                    && GetLastError() != ERROR_PIPE_CONNECTED
                {
                    DisconnectNamedPipe(h);
                    std::thread::sleep(Duration::from_millis(10));
                    continue;
                }
            }
            if let Some(client) = peer(&pipe, None) {
                let Some(reply) = monitor() else { return };
                if let Ok(mut bytes) = serde_json::to_vec(&reply)
                    && bytes.len() < 4096
                {
                    bytes.push(b'\n');
                    let _ = (&pipe).write_all(&bytes);
                    // Bound the drain wait even if a peer never reads.
                    unsafe {
                        WaitForSingleObject(client.as_raw_handle(), 500);
                    }
                }
            }
            unsafe {
                DisconnectNamedPipe(h);
            }
        }
    }
}

fn receive(pid: u32) -> Option<Value> {
    let mut pipe = File::options()
        .read(true)
        .custom_flags(SECURITY_SQOS_PRESENT)
        .open(name(pid))
        .ok()?;
    let _peer = peer(&pipe, Some(pid))?;
    let until = Instant::now() + Duration::from_secs(2);
    let mut bytes = Vec::new();
    while Instant::now() < until {
        let mut count = 0;
        // SAFETY: query only the available byte count on this borrowed handle.
        if unsafe {
            PeekNamedPipe(
                pipe.as_raw_handle(),
                std::ptr::null_mut(),
                0,
                std::ptr::null_mut(),
                &mut count,
                std::ptr::null_mut(),
            )
        } == 0
        {
            return None;
        }
        if count == 0 {
            std::thread::sleep(Duration::from_millis(10));
            continue;
        }
        if count > 4096 || bytes.len() + count as usize > 4096 {
            return None;
        }
        let mut buf = [0; 4096];
        pipe.read_exact(&mut buf[..count as usize]).ok()?;
        bytes.extend_from_slice(&buf[..count as usize]);
        if bytes.ends_with(b"\n") {
            return serde_json::from_slice(&bytes).ok();
        }
    }
    None
}
pub fn run(pid: u32) -> i32 {
    let reply = receive(pid).unwrap_or_else(|| json!({"error":"offline"}));
    if writeln!(std::io::stdout().lock(), "{reply}").is_err() {
        return 50;
    }
    match reply["error"].as_str() {
        None => 0,
        Some("denied") => 41,
        Some("offline") => 42,
        Some("stale") => 43,
        _ => 44,
    }
}
