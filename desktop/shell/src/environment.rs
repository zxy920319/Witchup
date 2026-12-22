use super::*;
use witchup_core::tools::{
    environment::{Environment, review, save},
    skill_sync,
};
#[derive(serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    Review { id: i64, config: String },
    Baseline { id: i64 },
    History,
    Sync,
}
#[derive(Serialize)]
#[serde(untagged)]
pub enum Response {
    Snapshot(Environment),
    Outcome(&'static str),
    History(Vec<(i64, String)>),
}
#[tauri::command]
pub async fn environment_action(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    action: Action,
) -> Result<Response, &'static str> {
    let d = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || run(&d, &window, action))
        .await
        .map_err(|_| "interrupted")?
}
fn run(d: &Desktop, w: &tauri::WebviewWindow, action: Action) -> Result<Response, &'static str> {
    let live = || {
        w.label() == "main"
            && w.is_visible().unwrap_or(false)
            && d.job.lock().is_ok_and(|j| !j.paused && !j.quitting)
    };
    if !live() {
        return Err("inactive");
    }
    let confirm = |message: &str| {
        live() && cleanup::confirm_action(w, message, windows_sys::w!("确认本机环境操作")) && live()
    };
    let result: Result<Response, ()> = match action {
        Action::Review { id, config } => {
            return review(&d.dir, id, &config)
                .map(Response::Snapshot)
                .map_err(|err| match err.to_string().as_str() {
                    "limit" => "skill_limit",
                    "too large" | "too many entries" | "too deep" => "config_limit",
                    "ambiguous" | "object required" | "invalid section" => "config_invalid",
                    _ => "review_failed",
                });
        }
        Action::Baseline { id } => {
            let ok=save(&d.dir,id,|n|confirm(&format!("将此扫描范围中的 {n} 个 Skill 路径和已有摘要保存为本机对照基线？将替换该范围的旧基线，不保存手动配置。"))).map_err(|_|"baseline_failed")?;
            Ok(Response::Outcome(if ok { "saved" } else { "cancelled" }))
        }
        Action::History => skill_sync::history(&d.dir)
            .map(Response::History)
            .map_err(|_| ()),
        Action::Sync => {
            let _lock = d.cleanup.try_lock().map_err(|_| "busy")?;
            let idle = || {
                live()
                    && d.job.lock().is_ok_and(|j| {
                        !j.delegated() && j.grant.is_none() && j.backup_review_stop.is_none()
                    })
            };
            skill_sync::apply(&d.dir,||confirm("调用已核验的 Witchup CLI 同步当前用户的 Witchup Skill？会写入当前用户 .agents/skills，可能移除已识别的旧版官方 Skill。遇到本地修改时保留并提示核对。不会同步项目中的其他 Skill。"),idle).map(Response::Outcome).map_err(|_|())
        }
    };
    result.map_err(|_| "unconfirmed")
}
