use super::*;
use std::sync::atomic::{AtomicBool, Ordering};
use witchup_core::duplicates::{Filter, Page, Stats, check};

pub(super) struct Run {
    token: String,
    stop: Arc<AtomicBool>,
    stats: Stats,
}
impl Run {
    pub(super) fn stop(&self) {
        self.stop.store(true, Ordering::Release)
    }
}
struct Guard(Arc<Desktop>);
impl Drop for Guard {
    fn drop(&mut self) {
        if let Ok(mut j) = self.0.job.lock() {
            j.duplicate = None;
        }
    }
}

fn visible(w: &tauri::WebviewWindow) -> bool {
    product_enabled()
        && distribution_ready()
        && w.label() == "main"
        && w.is_visible().unwrap_or(false)
}

#[tauri::command]
pub async fn check_duplicates(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    token: String,
    filter: Filter,
) -> Result<Option<Page>, &'static str> {
    let d = state.inner().clone();
    if !visible(&window) || token.is_empty() || token.len() > 64 {
        return Err("unavailable");
    }
    let stop = Arc::new(AtomicBool::new(false));
    {
        let mut j = d.job.lock().map_err(|_| "busy")?;
        if j.paused || j.quitting || j.draining() || j.pending_work() {
            return Err("busy");
        }
        j.duplicate = Some(Run {
            token: token.clone(),
            stop: stop.clone(),
            stats: Stats::default(),
        });
    }
    let guard = Guard(d.clone());
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = guard;
        let _gate = d.candidates.try_lock().map_err(|_| "busy")?;
        let image = worker_image().map_err(|_| "worker")?;
        let result = check(
            &d.dir,
            &image,
            &filter,
            stop.clone(),
            |text| {
                visible(&window)
                    && cleanup::confirm_action(&window, text, windows_sys::w!("确认本次内容查重"))
                    && visible(&window)
            },
            |stats| {
                if let Ok(mut job) = d.job.lock()
                    && let Some(run) = job.duplicate.as_mut()
                {
                    run.stats = stats;
                }
            },
        );
        if stop.load(Ordering::Acquire) || !visible(&window) {
            return Ok(None);
        }
        let Some(report) = result.map_err(|_| "changed")? else {
            return Ok(None);
        };
        let page = report.page(&d.dir, 0).map_err(|_| "changed")?;
        let mut slot = d.duplicate_report.lock().map_err(|_| "busy")?;
        if stop.load(Ordering::Acquire) {
            return Ok(None);
        }
        *slot = Some((token, report));
        Ok(Some(page))
    })
    .await
    .map_err(|_| "interrupted")?
}
#[tauri::command]
pub fn duplicate_progress(
    state: State<Arc<Desktop>>,
    token: String,
    cancel: bool,
) -> Option<Stats> {
    let j = state.job.lock().ok()?;
    let stats = j
        .duplicate
        .as_ref()
        .filter(|r| r.token == token)
        .map(|run| {
            if cancel {
                run.stop()
            }
            run.stats
        });
    drop(j);
    if cancel
        && let Ok(mut slot) = state.duplicate_report.try_lock()
        && slot.as_ref().is_some_and(|(k, _)| *k == token)
    {
        slot.take();
    }
    stats
}
#[tauri::command]
pub async fn duplicate_result(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    token: String,
    offset: u64,
    entry: Option<i64>,
) -> Result<Option<Page>, &'static str> {
    let d = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        if !visible(&window) {
            return Err("unavailable");
        }
        let slot = d.duplicate_report.try_lock().map_err(|_| "busy")?;
        let (_, report) = slot
            .as_ref()
            .filter(|(k, _)| *k == token)
            .ok_or("changed")?;
        if let Some(key) = entry {
            report
                .locate(&d.dir, key, |path| {
                    if !visible(&window) {
                        return Err("hidden".into());
                    }
                    vault::reveal(path)
                })
                .map_err(|_| "changed")?;
            Ok(None)
        } else {
            report.page(&d.dir, offset).map(Some).map_err(|_| "changed")
        }
    })
    .await
    .map_err(|_| "interrupted")?
}
