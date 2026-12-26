//! Optional Deck entry point for the CLI's manual project link flow.
use super::*;
use wumode_core::{saved, tools::onboarding};
use wumode_core::tools::bridge::workspace::{Report, Target};

#[derive(Serialize)]
pub struct Chosen {
    choice: [u8; 16],
    link: onboarding::LinkResult,
}

fn available(window: &tauri::WebviewWindow) -> bool {
    window.label() == "main" && window.is_visible().unwrap_or(false) && product_enabled()
}

#[tauri::command]
pub async fn workspace_access(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    target: Target,
) -> Result<Report, &'static str> {
    if !available(&window) {
        return Err("unavailable");
    }
    let d = state.inner().clone();
    let probe = {
        let mut job = d.job.lock().map_err(|_| "unavailable")?;
        if job.quitting || job.paused {
            return Err("unavailable");
        }
        job.workspace_access.begin(target).ok_or("invalid_target")?
    };
    let result = tauri::async_runtime::spawn_blocking(move || probe.run())
        .await
        .map_err(|_| "unavailable")?;
    if !available(&window) {
        return Err("unavailable");
    }
    let mut job = d.job.lock().map_err(|_| "unavailable")?;
    if job.quitting || job.paused {
        return Err("unavailable");
    }
    job.workspace_access.finish(result).ok_or("stale_target")
}

#[tauri::command]
pub async fn link_project_choose(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
) -> Result<Option<Chosen>, String> {
    if !available(&window) {
        return Err("窗口不可用".into());
    }
    let dir = state.dir.clone();
    let chosen =
        tauri::async_runtime::spawn_blocking(move || -> wumode_core::Result<Option<Chosen>> {
            let Some(path) = rfd::FileDialog::new().set_parent(&window)
                .set_title("选择要关联到 Hub 的本地项目目录")
                .pick_folder()
            else {
                return Ok(None);
            };
            let choice = saved::remember(&dir, &path)?;
            let link = onboarding::candidates(&path)?;
            Ok(Some(Chosen { choice, link }))
        })
        .await
        .map_err(|_| "操作中断".to_owned())?;
    chosen.map_err(|_| "CLI 不可用、摘要不符，或无法读取此目录".to_owned())
}

#[tauri::command]
pub async fn link_project_apply(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    choice: [u8; 16],
    project_id: String,
    relink: bool,
) -> Result<onboarding::LinkResult, String> {
    if !available(&window) {
        return Err("窗口不可用".into());
    }
    let dir = state.dir.clone();
    let applied = tauri::async_runtime::spawn_blocking(
        move || -> wumode_core::Result<onboarding::LinkResult> {
            let path = saved::path(&dir, choice)?;
            onboarding::link(&path, Some(&project_id), relink)
        },
    )
    .await
    .map_err(|_| "操作中断".to_owned())?;
    if applied.is_ok() {
        state.job.lock().unwrap().workspace_access.invalidate();
    }
    applied.map_err(|_| "CLI 不可用、摘要不符，或项目关联未确认".to_owned())
}
