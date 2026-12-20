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
    let mut buffer = [0; 16384];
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
pub struct Progress {
    pub phase: Phase,
    pub answer_available: bool,
    pub events: Vec<(u64, Option<u64>, Phase)>,
}
impl From<Phase> for Progress {
    fn from(phase: Phase) -> Self {
        Self {
            phase,
            answer_available: false,
            events: Vec::new(),
        }
    }
}
pub type LaunchReply = std::sync::mpsc::Sender<Value>;
pub fn serve(
    schedule: &Schedule,
    attached: Option<std::sync::mpsc::Sender<Value>>,
    mut perform: impl FnMut(Action) -> std::result::Result<Progress, &'static str>,
) -> Result<()> {
    use windows_sys::Win32::Storage::FileSystem::{FILE_TYPE_PIPE, GetFileType};
    // The launcher must capture the handle through a pipe, never a console or log.
    if attached.is_none() && unsafe { GetFileType(std::io::stdout().as_raw_handle()) } != FILE_TYPE_PIPE {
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
    let path: Vec<_> = format!("{}-{}", name(key.pid), key.operation_id).encode_utf16().chain([0]).collect();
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
    if let Some(reply) = attached {
        reply.send(serde_json::to_value(&key)?)?;
    } else {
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
                    Ok(progress) => json!({"operationId":key.operation_id,"requestId":key.request_id,
                        "project":key.project,"phase":progress.phase,"finished":progress.phase.finished(),
                        "answerAvailableInDesktop":progress.answer_available,
                        "events":progress.events,"truncated":progress.events.first().is_some_and(|e|e.0>1)}),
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
        let opened = File::options()
            .read(true)
            .write(true)
            .custom_flags(SECURITY_SQOS_PRESENT)
            .open(format!("{}-{}", name(handle.pid), handle.operation_id));
        let mut pipe = match opened {
            Ok(pipe) => pipe,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Some(json!({"error":"offline"}));
            }
            Err(e) if e.raw_os_error() == Some(231) => return Some(json!({"error":"busy"})),
            Err(_) => return Some(json!({"error":"denied"})),
        };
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
        Some("busy") => 45,
        _ => 44,
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Attach {
    recover: bool,
    plan: String,
}

/// Forward stdin through a same-user, same-image pipe before single-instance activation.
pub fn attach(pid: u32, recover: bool) -> i32 {
    use windows_sys::Win32::Storage::FileSystem::{FILE_TYPE_PIPE, GetFileType};
    if unsafe { GetFileType(std::io::stdout().as_raw_handle()) } != FILE_TYPE_PIPE {
        return 41;
    }
    let forward = || -> Option<Value> {
        let mut pipe = File::options().read(true).write(true).custom_flags(SECURITY_SQOS_PRESENT)
            .open(format!("{}-attach", name(pid))).ok()?;
        let _server = peer(&pipe, Some(pid))?;
        let mut plan = String::new();
        std::io::stdin().take(6402).read_to_string(&mut plan).ok()?;
        if plan.len() > 6401 { return None; }
        let mut bytes = serde_json::to_vec(&Attach { recover, plan }).ok()?;
        bytes.push(b'\n');
        pipe.write_all(&bytes).ok()?;
        let mut reply = String::new();
        std::io::BufRead::read_line(&mut std::io::BufReader::new(pipe.take(2048)), &mut reply).ok()?;
        serde_json::from_str(&reply).ok()
    };
    let body = forward().unwrap_or_else(|| json!({"error":"offline"}));
    if writeln!(std::io::stdout().lock(), "{body}").is_err() { return 50; }
    if body.get("error").is_some() { 44 } else { 0 }
}

pub fn listen(
    dir: &std::path::Path,
    mut accept: impl FnMut(Schedule, std::sync::mpsc::Sender<Value>),
    available: impl Fn(bool) -> bool,
) -> Result<()> {
    let path: Vec<_> = format!("{}-attach", name(std::process::id())).encode_utf16().chain([0]).collect();
    // One resident listener. Each approved operation gets its own scoped channel.
    let mut pipe = unsafe {
        let h = CreateNamedPipeW(path.as_ptr(), PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_REJECT_REMOTE_CLIENTS, 1, 16384, 16384, 500, std::ptr::null());
        if h == INVALID_HANDLE_VALUE { return Err("attach endpoint unavailable".into()); }
        File::from_raw_handle(h)
    };
    loop {
        let h = pipe.as_raw_handle();
        if unsafe { ConnectNamedPipe(h, std::ptr::null_mut()) == 0 && GetLastError() != ERROR_PIPE_CONNECTED } {
            return Err("attach endpoint closed".into());
        }
        if let Some(client) = peer(&pipe, None) {
            let mut handle = || -> Option<Value> {
                let request: Attach = serde_json::from_slice(&read(&mut pipe)?).ok()?;
                let plan = Schedule::parse(request.plan.as_bytes()).ok()?;
                if plan.origin.is_some() || !available(request.recover) { return None; }
                if request.recover {
                    let id = plan.execution.clone();
                    let phase = crate::tools::proposal::recover_operation(dir, &plan.into_plan().ok()?).ok()?;
                    return Some(json!({"operationId":id,"phase":phase,"replay":false}));
                }
                let (tx, rx) = std::sync::mpsc::channel();
                accept(plan, tx);
                rx.recv_timeout(Duration::from_secs(5)).ok()
            };
            let result = handle().unwrap_or_else(|| json!({"error":"unknown","replay":false}));
            if send(&mut pipe, &result).is_some() {
                unsafe { WaitForSingleObject(client.as_raw_handle(), 500); }
            }
        }
        unsafe { DisconnectNamedPipe(h); }
    }
}

/// Only invoked under the desktop's startup and single-instance gates.
pub fn recover(dir: &std::path::Path) -> i32 {
    let result = (|| -> Result<Value> {
        let mut bytes = Vec::new();
        std::io::stdin().take(6402).read_to_end(&mut bytes)?;
        let schedule = Schedule::parse(&bytes)?;
        if schedule.origin.is_some() {
            return Err("existing binding required".into());
        }
        let operation = schedule.execution.clone();
        let phase = crate::tools::proposal::recover_operation(dir, &schedule.into_plan()?)?;
        Ok(json!({"operationId":operation,"phase":phase,"replay":false}))
    })();
    let (body, code) = match result {
        Ok(body) => (body, 0),
        Err(_) => (json!({"error":"unknown","replay":false}), 44),
    };
    let mut out = std::io::stdout().lock();
    if writeln!(out, "{body}").and_then(|_| out.flush()).is_err() {
        return 50;
    }
    code
}
