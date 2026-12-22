use super::*;
use std::sync::atomic::{AtomicU64, Ordering};
use witchup_core::tools::docker::{Inventory, inventory};
#[derive(Default)]
pub(super) struct Session {
    next: AtomicU64,
    loaded: Mutex<Option<Arc<Inventory>>>,
    operation: Mutex<()>,
}
impl Session {
    pub(super) fn summary(&self, generation: u64, index: usize) -> Option<serde_json::Value> {
        let guard = self.loaded.lock().ok()?;
        if self.next.load(Ordering::Acquire) != generation {
            return None;
        }
        Some(serde_json::json!({"Docker 资源统计":guard.as_ref()?.totals.get(index)?}))
    }
    pub(super) fn metadata(&self, generation: u64, index: usize) -> Option<serde_json::Value> {
        let guard = self.loaded.lock().ok()?;
        if self.next.load(Ordering::Acquire) != generation {
            return None;
        }
        let mut item = serde_json::to_value(guard.as_ref()?.rows.get(index)?).ok()?;
        item.as_object_mut()?.remove("id");
        Some(serde_json::json!({"Docker":item}))
    }
    pub(super) fn clear(&self) {
        self.next.fetch_add(1, Ordering::AcqRel);
        if let Ok(mut slot) = self.loaded.lock() {
            *slot = None
        }
    }
    fn valid(&self, d: &Desktop, w: &tauri::WebviewWindow, id: u64) -> bool {
        w.label() == "main"
            && w.is_visible().unwrap_or(false)
            && self.next.load(Ordering::Acquire) == id
            && d.job.lock().is_ok_and(|j| !j.paused && !j.quitting)
    }
}
#[tauri::command]
pub fn close_docker(state: State<'_, Arc<Desktop>>, window: tauri::WebviewWindow) {
    if window.label() == "main" {
        state.docker.clear()
    }
}
#[tauri::command]
pub async fn read_docker(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
) -> Result<Option<(u64, Arc<Inventory>)>, ()> {
    let d = state.inner().clone();
    if window.label() != "main" {
        return Err(());
    }
    tauri::async_runtime::spawn_blocking(move || read_snapshot(&d, &window, true))
        .await
        .map_err(|_| ())?
}
#[derive(serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    Remove { index: usize },
    PruneCache { days: Option<u16> },
    Protect { index: usize, locked: bool },
}
#[tauri::command]
pub async fn quick_docker(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    generation: u64,
    images: Vec<usize>,
    days: Option<u16>,
) -> Result<Vec<&'static str>, ()> {
    let d = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let s = &d.docker;
        let _lock = s.operation.try_lock().map_err(|_| ())?;
        let valid = || s.valid(&d, &window, generation) && cleanup::check(&window, &d);
        if !valid()
            || (images.is_empty() && days.is_none())
            || images.len() > 20
            || days.is_some_and(|n| !matches!(n, 1 | 3 | 7 | 30 | 90 | 180))
        {
            return Err(());
        }
        let view = s.loaded.lock().map_err(|_| ())?.take().ok_or(())?;
        if images
            .iter()
            .enumerate()
            .any(|(i, &n)| !view.quick_image(n) || images[..i].contains(&n))
        {
            return Err(());
        }
        let mut results = vec![];
        let confirm = |msg: &str| {
            valid()
                && cleanup::confirm_action(&window, msg, windows_sys::w!("确认本机 Docker 操作"))
                && valid()
        };
        if let Some(n) = days {
            let outcome = view
                .prune(&d.dir, n, valid, confirm)
                .unwrap_or("unconfirmed");
            results.push(outcome);
            if outcome != "pruned" {
                return Ok(results);
            }
        }
        for index in images {
            if !valid() {
                break;
            }
            let outcome = view
                .apply(&d.dir, Some(index), valid, confirm)
                .unwrap_or("unconfirmed");
            results.push(outcome);
            if outcome != "removed" {
                break;
            }
        }
        Ok(results)
    })
    .await
    .map_err(|_| ())?
}
#[derive(serde::Serialize)]
pub struct ActionResult {
    status: &'static str,
    before: Vec<[String; 4]>,
    report: Option<(u64, Arc<Inventory>)>,
}
#[tauri::command]
pub async fn docker_action(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    generation: u64,
    action: Action,
) -> Result<ActionResult, ()> {
    let d = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let s = &d.docker;
        let _lock = s.operation.try_lock().map_err(|_| ())?;
        let valid =
            || s.valid(&d, &window, generation) && d.job.lock().is_ok_and(|j| !j.delegated());
        if !valid() {
            return Err(());
        }
        let view = s.loaded.lock().map_err(|_| ())?.take().ok_or(())?;
        let (index, days) = match action {
            Action::Remove { index } => (Some(index), 30),
            Action::PruneCache { days } => (None, days.unwrap_or(30)),
            Action::Protect { index, locked } => {
                let status = view
                    .protect(&d.dir, index, locked, |message| {
                        valid()
                            && cleanup::confirm_action(
                                &window,
                                message,
                                windows_sys::w!("Docker 保护"),
                            )
                            && valid()
                    })
                    .map_err(|_| ())?;
                return Ok(ActionResult {
                    status,
                    before: vec![],
                    report: None,
                });
            }
        };
        let outcome = view
            .maintain(&d.dir, index, days, valid, |message| {
                cleanup::confirm_action(&window, message, windows_sys::w!("确认本机 Docker 操作"))
            })
            .map_err(|_| ())?;
        let report = if let Some(mut after) = outcome.after {
            after.load_protection(&d.dir).map_err(|_| ())?;
            if !valid() {
                return Err(());
            }
            let mut slot = s.loaded.lock().map_err(|_| ())?;
            let next = generation.wrapping_add(1);
            s.next
                .compare_exchange(generation, next, Ordering::AcqRel, Ordering::Acquire)
                .map_err(|_| ())?;
            let snapshot = Arc::new(after);
            *slot = Some(snapshot.clone());
            Some((next, snapshot))
        } else {
            None
        };
        Ok(ActionResult {
            status: outcome.status,
            before: outcome.before,
            report,
        })
    })
    .await
    .map_err(|_| ())?
}

pub(super) fn read_snapshot(
    d: &Arc<Desktop>,
    window: &tauri::WebviewWindow,
    prompt: bool,
) -> Result<Option<(u64, Arc<Inventory>)>, ()> {
    d.docker.clear();
    let id = d.docker.next.load(Ordering::Acquire);

    let s = &d.docker;
    let _lock = s.operation.try_lock().map_err(|_| ())?;
    let valid = || s.valid(&d, &window, id);
    if !valid()
        || (prompt
            && !cleanup::confirm_action(
                &window,
                "仅本次通过已核验的 Docker 工具读取本机容器、镜像、卷与容量？不连接远端，不读取个人配置，不清理资源。",
                windows_sys::w!("读取本机 Docker"),
            ))
        || !valid()
    {
        return Ok(None);
    }
    let mut snapshot = inventory(valid).map_err(|_| ())?;
    snapshot.load_protection(&d.dir).map_err(|_| ())?;
    let view = Arc::new(snapshot);
    let rows = view.clone();
    let mut slot = s.loaded.lock().map_err(|_| ())?;
    if s.next.load(Ordering::Acquire) != id {
        return Ok(None);
    }
    *slot = Some(view);
    Ok(Some((id, rows)))
}
