//! A single host-selected plan. The native launcher receives a short-lived
//! capability on its private stdout. Never put it in argv or the WebView.
use super::summary::peer;
use crate::{
    Result,
    delegation::nonce,
    tools::proposal::{Phase, Schedule},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{Read, Write},
    os::windows::{
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle},
    },
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{ERROR_PIPE_CONNECTED, GetLastError, INVALID_HANDLE_VALUE},
    Storage::FileSystem::{
        FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX, SECURITY_SQOS_PRESENT,
    },
    System::{Pipes::*, Threading::WaitForSingleObject},
};

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Submit,
    Status,
    Cancel,
}
#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Handle {
    version: u8,
    pid: u32,
    request_id: String,
    operation_id: String,
    project: String,
    digest: [u8; 32],
    secret: [u8; 16],
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Call {
    handle: Handle,
    action: Action,
}

fn name(pid: u32) -> String {
    format!(r"\\.\pipe\witchup-task-v1-{pid}")
}
fn read(pipe: &mut File) -> Option<Vec<u8>> {
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut buffer = [0; 2048];
    let mut used = 0;
    while Instant::now() < deadline {
        let mut size = 0;
        // SAFETY: the connected file is live and the count pointer is writable.
        if unsafe {
            PeekNamedPipe(
                pipe.as_raw_handle(),
                std::ptr::null_mut(),
                0,
                std::ptr::null_mut(),
                &mut size,
                std::ptr::null_mut(),
            )
        } == 0
        {
            return None;
        }
        if size == 0 {
            std::thread::sleep(Duration::from_millis(10));
            continue;
        }
        let end = used + size as usize;
        if end > buffer.len() {
            return None;
        }
        pipe.read_exact(&mut buffer[used..end]).ok()?;
        used = end;
        if buffer[used - 1] == b'\n' {
            return Some(buffer[..used].to_vec());
        }
    }
    None
}
fn send(pipe: &mut File, body: &impl Serialize) -> Option<()> {
    let mut bytes = serde_json::to_vec(body).ok()?;
    if bytes.len() >= 2048 {
        return None;
    }
    bytes.push(b'\n');
    pipe.write_all(&bytes).ok()
}
pub fn serve(
    schedule: &Schedule,
    mut perform: impl FnMut(Action) -> std::result::Result<Phase, &'static str>,
) -> Result<()> {
    use windows_sys::Win32::Storage::FileSystem::{FILE_TYPE_PIPE, GetFileType};
    // The launcher must capture the handle through a pipe, never a console or log.
    if unsafe { GetFileType(std::io::stdout().as_raw_handle()) } != FILE_TYPE_PIPE {
        return Err("private reply pipe required".into());
    }
    if !schedule.ready() || schedule.origin.is_some() {
        return Err("existing binding required".into());
    }
    let key = Handle {
        version: 1,
        pid: std::process::id(),
        request_id: schedule.request.clone(),
        operation_id: schedule.execution.clone(),
        project: schedule.project.clone(),
        digest: Sha256::digest(schedule.clone().into_plan()?.as_ref()).into(),
        secret: nonce()?,
    };
    let path: Vec<_> = name(key.pid).encode_utf16().chain([0]).collect();
    // SAFETY: nul-terminated pipe name, unique instance, local connections only.
    let mut pipe = unsafe {
        let h = CreateNamedPipeW(
            path.as_ptr(),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_REJECT_REMOTE_CLIENTS,
            1,
            4096,
            4096,
            500,
            std::ptr::null(),
        );
        if h == INVALID_HANDLE_VALUE {
            return Err("task endpoint unavailable".into());
        }
        File::from_raw_handle(h)
    };
    let expires = Instant::now() + Duration::from_secs(900);
    {
        let mut out = std::io::stdout().lock();
        writeln!(out, "{}", serde_json::to_string(&key)?)?;
        out.flush()?;
    }
    loop {
        let h = pipe.as_raw_handle();
        // SAFETY: synchronous single-instance owner. Disconnect before reuse.
        if unsafe {
            ConnectNamedPipe(h, std::ptr::null_mut()) == 0 && GetLastError() != ERROR_PIPE_CONNECTED
        } {
            return Err("task channel closed".into());
        }
        if let Some(client) = peer(&pipe, None) {
            let call = read(&mut pipe).and_then(|b| serde_json::from_slice::<Call>(&b).ok());
            let response = match call {
                Some(c) if c.handle == key && Instant::now() >= expires => {
                    json!({"error":"expired"})
                }
                Some(c) if c.handle == key => match perform(c.action) {
                    Ok(phase) => json!({"operationId":key.operation_id,"phase":phase}),
                    Err(code) => json!({"error":code}),
                },
                _ => json!({"error":"denied"}),
            };
            if send(&mut pipe, &response).is_some() {
                // SAFETY: the peer process handle remains owned for the bounded wait.
                unsafe {
                    WaitForSingleObject(client.as_raw_handle(), 500);
                }
            }
        }
        unsafe {
            DisconnectNamedPipe(h);
        }
        if Instant::now() >= expires {
            return Ok(());
        }
    }
}
pub fn run(action: Action) -> i32 {
    let mut bytes = Vec::new();
    if std::io::stdin().take(1537).read_to_end(&mut bytes).is_err() || bytes.len() > 1536 {
        return 2;
    }
    let Ok(handle) = serde_json::from_slice::<Handle>(&bytes) else {
        return 2;
    };
    if handle.version != 1 || handle.pid == 0 {
        return 2;
    }
    let exchange = || -> Option<Value> {
        let mut pipe = File::options()
            .read(true)
            .write(true)
            .custom_flags(SECURITY_SQOS_PRESENT)
            .open(name(handle.pid))
            .ok()?;
        let _server = peer(&pipe, Some(handle.pid))?;
        send(&mut pipe, &Call { action, handle })?;
        let reply = read(&mut pipe)?;
        serde_json::from_slice(&reply).ok()
    };
    let reply = exchange().unwrap_or_else(|| json!({"error":"unknown"}));
    if writeln!(std::io::stdout().lock(), "{reply}").is_err() {
        return 50;
    }
    match reply["error"].as_str() {
        None => 0,
        Some("denied") => 41,
        Some("offline") => 42,
        Some("expired") => 43,
        _ => 44,
    }
}
