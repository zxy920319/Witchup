use super::*;
use std::sync::atomic::{AtomicU64, Ordering};
use witchup_core::processes::{Outcome, Selection, Snapshot, snapshot};

#[derive(Default)]
pub(super) struct Session {
    generation: AtomicU64,
    current: Mutex<Option<Arc<Snapshot>>>,
    operation: Mutex<()>,
}
impl Session {
    pub(super) fn clear(&self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
        if let Ok(mut current) = self.current.lock() {
            *current = None
        }
    }
}
#[derive(Serialize)]
pub struct View {
    generation: u64,
    report: Arc<Snapshot>,
}
fn live(d: &Desktop, w: &tauri::WebviewWindow, generation: u64) -> bool {
    d.processes.generation.load(Ordering::Acquire) == generation
        && w.label() == "main"
        && w.is_visible().unwrap_or(false)
        && d.job.lock().is_ok_and(|j| !j.paused && !j.quitting)
}

#[tauri::command]
pub fn close_processes(state: State<'_, Arc<Desktop>>, window: tauri::WebviewWindow) {
    if window.label() == "main" {
        state.processes.clear()
    }
}
#[tauri::command]
pub async fn read_processes(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
) -> Result<Option<View>, ()> {
    if window.label() != "main" {
        return Err(());
    }
    let d = state.inner().clone();
    let generation = d.processes.generation.load(Ordering::Acquire);
    tauri::async_runtime::spawn_blocking(move || read(&d, &window, generation))
        .await
        .map_err(|_| ())?
}
fn read(d: &Desktop, w: &tauri::WebviewWindow, generation: u64) -> Result<Option<View>, ()> {
    let _guard = d.processes.operation.try_lock().map_err(|_| ())?;
    let active = || live(d, w, generation);
    if !active()
        || !cleanup::confirm_action(
            w,
            "仅本次读取本机进程名称、进程号、启动身份、父进程、图标、CPU、内存、GPU、专用显存和本机 TCP 监听端口，并核对本机受托任务及最近 50 条停止记录？列表保留至清空、离开或隐藏窗口。程序路径仅用于本机核对，不采集命令行或会话。不会停止程序。",
            windows_sys::w!("读取本机进程"),
        )
        || !active()
    {
        return Ok(None);
    }
    let report = Arc::new(snapshot(&d.dir, active).map_err(|_| ())?);
    if !active() {
        return Err(());
    }
    let mut slot = d.processes.current.lock().map_err(|_| ())?;
    if d.processes.generation.load(Ordering::Acquire) != generation {
        return Err(());
    }
    let generation = d
        .processes
        .generation
        .compare_exchange(
            generation,
            generation + 1,
            Ordering::AcqRel,
            Ordering::Acquire,
        )
        .map_err(|_| ())?
        + 1;
    *slot = Some(report.clone());
    Ok(Some(View { generation, report }))
}
#[derive(serde::Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub enum Action {
    Known { target: Selection, value: bool },
    Stop { targets: Vec<Selection> },
}
#[derive(Serialize)]
pub struct Response {
    changed: bool,
    affected: Vec<u32>,
    results: Vec<Outcome>,
}
#[tauri::command]
pub async fn process_action(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    generation: u64,
    action: Action,
) -> Result<Response, ()> {
    let d = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || act(&d, &window, generation, action))
        .await
        .map_err(|_| ())?
}
fn act(
    d: &Desktop,
    w: &tauri::WebviewWindow,
    generation: u64,
    action: Action,
) -> Result<Response, ()> {
    let _guard = d.processes.operation.try_lock().map_err(|_| ())?;
    let active = || live(d, w, generation);
    if !active() {
        return Err(());
    }
    let report = d
        .processes
        .current
        .lock()
        .map_err(|_| ())?
        .clone()
        .ok_or(())?;
    let answer = match action {
        Action::Known { target, value } => {
            let label = if value {
                "记为已知"
            } else {
                "移出已知分组"
            };
            let changed=report.known(&d.dir,&target,value,|path|{
                active()&&cleanup::confirm_action(w,&format!("将以下程序位置{label}？仅保存位置指纹用于分组，不授予停止权限。\n{path}"),windows_sys::w!("本机分组"))&&active()
            }).map_err(|_|())?;
            Response {
                changed,
                affected: report.same_image(&target).map_err(|_| ())?,
                results: Vec::new(),
            }
        }
        Action::Stop { targets } => {
            let allowed = || {
                active()
                    && d.job
                        .lock()
                        .is_ok_and(|j| !j.delegated() && j.grant.is_none() && j.backup_review_stop.is_none())
            };
            let results=report.stop(&d.dir,&targets,allowed,|names|{
                allowed()&&cleanup::confirm_action(w,&format!("强制结束以下选中进程？可能丢失未保存的数据。不会递归结束子进程。\n{names}"),windows_sys::w!("确认停止选中进程"))&&allowed()
            }).map_err(|_|())?;
            Response {
                affected: Vec::new(),
                changed: !results.is_empty(),
                results,
            }
        }
    };
    Ok(answer)
}
