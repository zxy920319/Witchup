use super::*;
use serde_json::Value;
use wumode_core::overview as sources;
pub mod decisions;
pub(super) use decisions::update_decision;
include!(concat!(env!("OUT_DIR"), "/github_cli.rs"));

fn active(d: &Desktop) -> bool {
    product_enabled() && d.job.lock().is_ok_and(|j| !j.quitting && !j.paused)
}

pub(super) fn read(d: &Desktop, source: &str) -> Result<Value, String> {
    if !active(d) {
        return Err("应用已暂停".into());
    }
    let mut data = match source {
        "trees" => sources::trees::query(&d.dir)?,
        "pulls" => sources::pulls::query(&d.dir, GH_PIN)?,
        "pulls_shared" => sources::pulls::query_shared(&d.dir, GH_PIN)?,
        "sessions" | "hub" => sources::sessions::query(&d.dir, source == "hub")?,
        _ => return Err("未知来源".into()),
    };
    if !active(d) {
        return Err("查询已中断".into());
    }
    let origin = if source == "hub" { "sessions" } else { source };
    if sources::annotate(&d.dir, origin, &mut data).is_err() {
        data["markersUnavailable"] = true.into();
    }
    data["fetchedAt"] = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
        .into();
    let fetched = data["fetchedAt"].as_u64().unwrap_or_default();
    if sources::decisions::attach(&d.dir, source, &mut data, fetched).is_err() {
        data["decisionsUnavailable"] = true.into();
    }
    active(d).then_some(data).ok_or_else(|| "查询已中断".into())
}

fn visible(w: &tauri::WebviewWindow) -> bool {
    product_enabled() && w.label() == "worktrees" && w.is_visible().unwrap_or(false)
}

#[tauri::command]
pub async fn workspace_read(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    source: String,
) -> Result<Value, String> {
    if !visible(&window) {
        return Err("工作区窗口不可用".into());
    }
    let d = state.inner().clone();
    let data = tauri::async_runtime::spawn_blocking(move || read(&d, &source))
        .await
        .map_err(|_| "查询中断")??;
    visible(&window)
        .then_some(data)
        .ok_or_else(|| "窗口已关闭".into())
}

#[tauri::command]
pub async fn workspace_viewed(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    mask: u8,
    tokens: Vec<String>,
) -> Result<(), ()> {
    if !visible(&window) || !window.is_focused().unwrap_or(false) {
        return Err(());
    }
    let d = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        if !active(&d) || !visible(&window) || !window.is_focused().unwrap_or(false) {
            return Err(());
        }
        sources::viewed(&d.dir, mask, &tokens).map_err(|_| ())
    })
    .await
    .map_err(|_| ())?
}

#[tauri::command]
pub fn workspace_open_pr(window: tauri::WebviewWindow, url: String) -> Result<(), ()> {
    if !visible(&window) || !sources::github_pr(&url) {
        return Err(());
    }
    open_verified(&url)
}

#[tauri::command]
pub async fn workspace_board(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    scope: String,
    project: String,
    ticket: String,
) -> Result<(), ()> {
    let desktop = state.inner().clone();
    if !visible(&window) || !active(&desktop) {
        return Err(());
    }
    let dir = desktop.dir.clone();
    let url = tauri::async_runtime::spawn_blocking(move || {
        sources::sessions::board(&dir, &scope, &project, &ticket)
    })
    .await
    .map_err(|_| ())?
    .ok_or(())?;
    if !visible(&window) || !active(&desktop) {
        return Err(());
    }
    open_verified(&url)
}

pub(super) fn open_verified(url: &str) -> Result<(), ()> {
    let target: Vec<u16> = url.encode_utf16().chain([0]).collect();
    let result = unsafe {
        windows_sys::Win32::UI::Shell::ShellExecuteW(
            std::ptr::null_mut(),
            windows_sys::w!("open"),
            target.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            1,
        )
    };
    if (result as isize) <= 32 {
        return Err(());
    }
    Ok(())
}

#[tauri::command]
pub fn workspace_task(window: tauri::WebviewWindow, request: String) -> Result<(), ()> {
    if !visible(&window) {
        return Err(());
    }
    show_request(&window, &request)
}

fn show_request(window: &tauri::WebviewWindow, request: &str) -> Result<(), ()> {
    if request.len() > 128
        || !request
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_:.".contains(&b))
    {
        return Err(());
    }
    let app = window.app_handle();
    let main = app.get_webview_window("main").ok_or(())?;
    show(app);
    let id = serde_json::to_string(&request).map_err(|_| ())?;
    main.eval(format!(
        "window.dispatchEvent(new CustomEvent('wumode-show-task',{{detail:{id}}}))"
    ))
    .map_err(|_| ())
}
