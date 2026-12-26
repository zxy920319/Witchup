//! Explicit, short-lived local task view. No command lines, environment,
//! session files, remote endpoints or process memory are collected.
mod action;
mod resources;
use crate::{Result, store::control};
pub use action::{Outcome, Selection};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    mem::size_of,
    path::{Path, PathBuf},
    ptr::null_mut,
};
use windows_sys::Win32::{
    Foundation::*,
    NetworkManagement::IpHelper::*,
    Security::*,
    System::{
        Diagnostics::ToolHelp::*, ProcessStatus::*, SystemInformation::GetSystemWindowsDirectoryW,
        Threading::*,
    },
    UI::WindowsAndMessaging::*,
};

#[derive(Serialize, Clone)]
pub struct Row {
    pub pid: u32,
    pub name: String,
    pub birth: String,
    pub parent: Option<u32>,
    pub ports: Vec<u16>,
    pub memory: Option<usize>,
    pub reason: Option<&'static str>,
    pub known: bool,
    #[serde(flatten)]
    resources: resources::Metrics,
    #[serde(skip)]
    path: Option<String>,
}
#[derive(Serialize)]
pub struct Snapshot {
    #[serde(skip)]
    created: std::time::Instant,
    history: Vec<action::Receipt>,
    rows: Vec<Row>,
    pub ports_complete: bool,
}
struct Handle(HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}

fn handle(pid: u32, stop: bool) -> Option<Handle> {
    let rights = PROCESS_QUERY_LIMITED_INFORMATION
        | PROCESS_SYNCHRONIZE
        | if stop { PROCESS_TERMINATE } else { 0 };
    let raw = unsafe { OpenProcess(rights, 0, pid) };
    (!raw.is_null()).then(|| Handle(raw))
}

fn birth(p: HANDLE) -> Option<u64> {
    let mut t = [FILETIME::default(); 4];
    if unsafe { GetProcessTimes(p, &mut t[0], &mut t[1], &mut t[2], &mut t[3]) } == 0 {
        return None;
    }
    Some((u64::from(t[0].dwHighDateTime) << 32) | u64::from(t[0].dwLowDateTime))
}
fn image(p: HANDLE) -> Option<String> {
    let mut buf = [0u16; 2048];
    let mut n = buf.len() as u32;
    if unsafe { QueryFullProcessImageNameW(p, 0, buf.as_mut_ptr(), &mut n) } == 0 {
        return None;
    }
    let s = String::from_utf16(&buf[..n as usize]).ok()?;
    if s.chars()
        .any(|c| c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
    {
        return None;
    }
    Some(s)
}
fn memory(p: HANDLE) -> Option<usize> {
    let mut mem = PROCESS_MEMORY_COUNTERS::default();
    (unsafe { K32GetProcessMemoryInfo(p, &mut mem, size_of::<PROCESS_MEMORY_COUNTERS>() as u32) }
        != 0)
        .then_some(mem.WorkingSetSize)
}
fn account(p: HANDLE) -> Option<(Vec<usize>, u32, bool)> {
    let mut raw = null_mut();
    if unsafe { OpenProcessToken(p, TOKEN_QUERY, &mut raw) } == 0 {
        return None;
    }
    let token = Handle(raw);
    let mut user = vec![0usize; 128];
    let mut session = 0u32;
    let mut elevated = 0u32;
    let mut n = 0;
    for (class, ptr, len) in [
        (
            TokenUser,
            user.as_mut_ptr().cast(),
            std::mem::size_of_val(user.as_slice()) as u32,
        ),
        (TokenSessionId, (&mut session as *mut u32).cast(), 4),
        (TokenElevation, (&mut elevated as *mut u32).cast(), 4),
    ] {
        if unsafe { GetTokenInformation(token.0, class, ptr, len, &mut n) } == 0 {
            return None;
        }
    }
    Some((user, session, elevated != 0))
}
fn same_user(p: HANDLE) -> bool {
    let Some((a, s, _)) = account(unsafe { GetCurrentProcess() }) else {
        return false;
    };
    let Some((b, t, false)) = account(p) else {
        return false;
    };
    if s == 0 || s != t {
        return false;
    }
    // TOKEN_USER contains a SID pointer into its own live aligned buffer.
    unsafe {
        EqualSid(
            (*a.as_ptr().cast::<TOKEN_USER>()).User.Sid,
            (*b.as_ptr().cast::<TOKEN_USER>()).User.Sid,
        ) != 0
    }
}

fn listeners(af: u32) -> Result<Vec<(u32, u16)>> {
    let mut buf = vec![0u32; 262144];
    let mut n = std::mem::size_of_val(buf.as_slice()) as u32;
    let rc = unsafe {
        GetExtendedTcpTable(
            buf.as_mut_ptr().cast(),
            &mut n,
            0,
            af,
            TCP_TABLE_OWNER_PID_LISTENER,
            0,
        )
    };
    if rc != 0 || n < 4 || n as usize > std::mem::size_of_val(buf.as_slice()) {
        return Err("listener table unavailable".into());
    }
    let count = buf[0] as usize;
    let mut ports = Vec::new();
    let stride = if af == 2 {
        size_of::<MIB_TCPROW_OWNER_PID>()
    } else {
        size_of::<MIB_TCP6ROW_OWNER_PID>()
    };
    if count > (n as usize - 4) / stride {
        return Err("listener table truncated".into());
    }
    for i in 0..count {
        let start = unsafe { buf.as_ptr().add(1 + i * stride / 4) };
        let (pid, port) = unsafe {
            if af == 2 {
                let r = &*start.cast::<MIB_TCPROW_OWNER_PID>();
                (r.dwOwningPid, r.dwLocalPort)
            } else {
                let r = &*start.cast::<MIB_TCP6ROW_OWNER_PID>();
                (r.dwOwningPid, r.dwLocalPort)
            }
        };
        ports.push((pid, u16::from_be(port as u16)));
    }
    Ok(ports)
}

type Parents = BTreeMap<u32, u32>;
fn parents() -> Result<Parents> {
    let h = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if h == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error().into());
    }
    let h = Handle(h);
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut ok = unsafe { Process32FirstW(h.0, &mut entry) };
    let mut map = Parents::new();
    while ok != 0 {
        map.insert(entry.th32ProcessID, entry.th32ParentProcessID);
        if map.len() > 16384 {
            return Err("too many processes".into());
        }
        ok = unsafe { Process32NextW(h.0, &mut entry) };
    }
    if unsafe { GetLastError() } != ERROR_NO_MORE_FILES || !map.contains_key(&std::process::id()) {
        return Err("incomplete process list".into());
    }
    Ok(map)
}
unsafe extern "system" fn visit(w: HWND, data: LPARAM) -> i32 {
    unsafe {
        if IsWindowVisible(w) != 0 {
            let mut pid = 0;
            GetWindowThreadProcessId(w, &mut pid);
            (*(data as *mut BTreeSet<u32>)).insert(pid);
        }
    }
    1
}
struct Guard {
    windows: BTreeSet<u32>,
    ancestors: BTreeSet<u32>,
    system: PathBuf,
}
impl Guard {
    fn read(map: &Parents) -> Result<Self> {
        let mut windows = BTreeSet::new();
        if unsafe { EnumWindows(Some(visit), (&mut windows as *mut BTreeSet<u32>) as isize) } == 0 {
            return Err("window state unknown".into());
        }
        let mut ancestors = BTreeSet::new();
        let mut current = std::process::id();
        while current != 0 && ancestors.insert(current) {
            let Some(parent) = map.get(&current) else {
                break;
            };
            current = *parent;
        }
        let mut path = [0u16; 512];
        let n = unsafe { GetSystemWindowsDirectoryW(path.as_mut_ptr(), 512) } as usize;
        if n == 0 || n >= 512 {
            return Err("system directory unknown".into());
        }
        let system = PathBuf::from(String::from_utf16(&path[..n])?.to_lowercase());
        Ok(Self {
            windows,
            ancestors,
            system,
        })
    }
    fn reason(&self, p: HANDLE, pid: u32, path: &str) -> Option<&'static str> {
        if self.ancestors.contains(&pid) {
            return Some("host");
        }
        if self.windows.contains(&pid) {
            return Some("visible");
        }
        let lower = path.to_lowercase();
        let file = Path::new(&lower);
        let name = file
            .file_stem()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        let mut critical = 1;
        if pid <= 4
            || !file.is_absolute()
            || file.starts_with(&self.system)
            || name.is_empty()
            || name.starts_with("witchup")
            || name.starts_with("wumode")
            || matches!(
                name,
                "code"
                    | "cursor"
                    | "chrome"
                    | "msedge"
                    | "firefox"
                    | "explorer"
                    | "windowsterminal"
                    | "ollama"
                    | "ollama app"
                    | "ollama_llama_server"
                    | "csrss"
                    | "wininit"
                    | "winlogon"
                    | "lsass"
                    | "svchost"
                    | "services"
                    | "dwm"
                    | "codex"
                    | "claude"
                    | "agy"
                    | "grok"
                    | "codebuddy"
                    | "deepseek harness"
                    | "dsh"
                    | "gemini"
                    | "opencode"
            )
            || unsafe { IsProcessCritical(p, &mut critical) } == 0
            || critical != 0
        {
            return Some("protected");
        }
        if !same_user(p) {
            return Some("account");
        }
        None
    }
}
fn marker(path: &str) -> [u8; 32] {
    Sha256::new()
        .chain_update(b"known-image-v1")
        .chain_update(path.to_lowercase())
        .finalize()
        .into()
}
fn db(dir: &Path) -> Result<rusqlite::Connection> {
    let db = control(dir)?;
    db.execute_batch("CREATE TABLE IF NOT EXISTS known_images(image BLOB PRIMARY KEY);
    CREATE TABLE IF NOT EXISTS stop_log(id INTEGER PRIMARY KEY,stamp INTEGER DEFAULT(unixepoch()),target BLOB NOT NULL,status TEXT NOT NULL)")?;
    Ok(db)
}

fn add_listeners(
    ports: &mut BTreeMap<u32, BTreeSet<u16>>,
    items: impl IntoIterator<Item = (u32, u16)>,
) {
    for (pid, port) in items {
        ports.entry(pid).or_default().insert(port);
    }
}

pub fn snapshot(dir: &Path, live: impl Fn() -> bool) -> Result<Snapshot> {
    if !live() {
        return Err("cancelled".into());
    }

    let known = db(dir)?
        .prepare("SELECT image FROM known_images LIMIT 4096")?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<BTreeSet<[u8; 32]>>>()?;
    let map = parents()?;
    let guard = Guard::read(&map)?;
    let mut ports = BTreeMap::<u32, BTreeSet<u16>>::new();
    let mut ports_complete = true;
    for family in [2, 23] {
        match listeners(family) {
            Ok(items) => add_listeners(&mut ports, items),
            Err(_) => ports_complete = false,
        }
    }
    let mut rows = Vec::new();
    let mut births = BTreeMap::new();
    for (&pid, &parent) in &map {
        if !live() {
            return Err("cancelled".into());
        }
        if pid <= 4 {
            continue;
        }
        let h = handle(pid, false);
        let p = h.as_ref().map(|h| h.0);
        let start = p.and_then(birth);
        let path = p.and_then(image);
        let name = path
            .as_deref()
            .and_then(|s| Path::new(s).file_name()?.to_str())
            .unwrap_or("未知进程")
            .to_owned();
        let reason = match (p, &path, start) {
            (Some(p), Some(path), Some(_)) => guard.reason(p, pid, path),
            _ => Some("unknown"),
        };
        if let Some(t) = start {
            births.insert(pid, t);
        }
        rows.push(Row {
            pid,
            name,
            birth: start.map(|s| s.to_string()).unwrap_or_default(),
            parent: Some(parent),
            ports: ports.remove(&pid).unwrap_or_default().into_iter().collect(),
            memory: p.and_then(memory),
            resources: Default::default(),
            reason,
            known: path.as_deref().is_some_and(|s| known.contains(&marker(s))),
            path,
        });
    }
    reconcile_parents(&mut rows, &births);
    resources::populate(dir, &mut rows, live)?;
    rows.sort_by_key(|r| std::cmp::Reverse(r.memory));
    Ok(Snapshot {
        created: std::time::Instant::now(),
        history: action::history(dir, &rows)?,
        rows,
        ports_complete,
    })
}

// A report does not carry any process control capabilities or command lines.
pub(crate) fn project_sample(
    dir: &Path,
    live: &impl Fn() -> bool,
) -> Result<(Vec<(PathBuf, serde_json::Value)>, bool, usize)> {
    let snap = snapshot(dir, live)?;
    let total = snap.rows.len();
    let mut rows = Vec::new();
    for row in snap.rows {
        if row.birth.is_empty()
            || handle(row.pid, false)
                .and_then(|h| birth(h.0))
                .is_none_or(|b| b.to_string() != row.birth)
        {
            continue;
        }
        let mut v = serde_json::to_value(&row)?;
        v.as_object_mut().unwrap().remove("icon");
        rows.push((PathBuf::from(row.path.unwrap_or_default()), v));
    }
    Ok((rows, snap.ports_complete, total))
}

fn reconcile_parents(rows: &mut [Row], births: &BTreeMap<u32, u64>) {
    for row in rows {
        row.parent = row.parent.filter(|parent| {
            *parent != row.pid
                && births
                    .get(parent)
                    .zip(births.get(&row.pid))
                    .is_some_and(|(a, b)| a <= b)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "explicit local resource sampling"]
    fn local_metrics() {
        let dir = tempfile::tempdir().unwrap();
        let data = snapshot(dir.path(), || true).unwrap();
        let value = serde_json::to_value(data).unwrap();
        let rows = value["rows"].as_array().unwrap();
        for field in ["gpu", "cpu", "vram", "icon", "task"] {
            println!(
                "{}: {}",
                field,
                rows.iter().filter(|r| !r[field].is_null()).count()
            );
        }
        assert!(rows.iter().any(|r| r["cpu"].is_number()));
    }
    #[test]
    fn process_inventory_projection() {
        let mut ports = BTreeMap::new();
        add_listeners(&mut ports, [(17, 3031), (17, 3030)]);
        add_listeners(&mut ports, [(17, 3031)]);
        let mut rows: Vec<_> = [
            (25, 0, 80),
            (17, 25, 81),
            (18, 99, 82),
            (19, 17, 75),
            (20, 0, 77),
        ]
        .into_iter()
        .map(|(pid, parent, start)| Row {
            pid,
            parent: Some(parent),
            birth: start.to_string(),
            name: if pid == 20 {
                "未知进程".into()
            } else {
                "sample.exe".into()
            },
            ports: ports.remove(&pid).unwrap_or_default().into_iter().collect(),
            memory: None,
            resources: Default::default(),
            reason: (pid == 20).then_some("unknown"),
            known: false,
            path: (pid != 20).then(|| r"D:\private\sample.exe".into()),
        })
        .collect();
        let births = rows
            .iter()
            .map(|r| (r.pid, r.birth.parse().unwrap()))
            .collect();
        reconcile_parents(&mut rows, &births);
        assert_eq!(
            rows.iter().map(|r| r.parent).collect::<Vec<_>>(),
            [None, Some(25), None, None, None]
        );
        let snap = Snapshot {
            created: std::time::Instant::now(),
            history: vec![],
            rows,
            ports_complete: true,
        };
        let value = serde_json::to_value(&snap).unwrap();
        assert_eq!(value["rows"][1]["ports"], serde_json::json!([3030, 3031]));
        assert_eq!(value["rows"][4]["reason"], "unknown");
        for row in value["rows"].as_array().unwrap() {
            assert_eq!(row.as_object().unwrap().len(), 13);
            for field in [
                "pid", "name", "birth", "parent", "ports", "memory", "reason", "known",
            ] {
                assert!(row.get(field).is_some());
            }
        }
        assert!(!value.to_string().contains("private"));
    }

    #[test]
    fn host_chain_and_system_path_are_ineligible() {
        let pid = std::process::id();
        let ancestor = if pid == 25 { 26 } else { 25 };
        let guard = Guard::read(&[(pid, ancestor)].into_iter().collect()).unwrap();
        let handle = handle(pid, false).unwrap();
        assert_eq!(
            guard.reason(handle.0, ancestor, r"D:\fixture\sample.exe"),
            Some("host")
        );
        let system = guard.system.join("sample.exe");
        assert_eq!(
            guard.reason(handle.0, 0, system.to_str().unwrap()),
            Some("protected")
        );
        let outside = (100..50000)
            .find(|n| !guard.windows.contains(n) && !guard.ancestors.contains(n))
            .unwrap();
        assert_eq!(
            guard.reason(handle.0, outside, system.to_str().unwrap()),
            Some("protected")
        );
    }
}

// Only use image paths, creation times and TCP ownership. Never inspect command lines.
pub(crate) fn checkout_busy(root:&Path)->Result<Option<String>> {
    let mut ports=BTreeMap::<u32,BTreeSet<u16>>::new();
    for family in [2,23]{add_listeners(&mut ports,listeners(family)?);}
    let prefix=root.to_string_lossy().trim_start_matches(r"\\?\").to_lowercase();
    let mut found=Vec::new();
    for &pid in parents()?.keys(){
        if pid<=4 {continue;}
        let Some(h)=handle(pid,false) else {continue};
        let Some(path)=image(h.0) else {continue};
        if !Path::new(&path.trim_start_matches(r"\\?\").to_lowercase()).starts_with(&prefix){continue;}
        let born=birth(h.0).ok_or("unknown process")?;
        let now=handle(pid,false).ok_or("changed process")?;
        if birth(now.0)!=Some(born){return Err("changed process".into());}
        let detail=ports.get(&pid).map(|p|format!("，监听端口 {p:?}")).unwrap_or_default();
        found.push(format!("进程 {pid} 正在使用工作树{detail}"));
    }
    Ok((!found.is_empty()).then(||found.join("、")))
}

#[test]
fn checkout_tcp_owner()->Result<()>{
    let listener=std::net::TcpListener::bind("127.0.0.1:0")?;
    let port=listener.local_addr()?.port();
    let exe=std::env::current_exe()?;
    let reason=checkout_busy(exe.parent().unwrap())?.ok_or("owner missing")?;
    assert!(reason.contains(&port.to_string()),"{reason}");
    Ok(())
}
