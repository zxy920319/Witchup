use super::*;
include!(concat!(env!("OUT_DIR"), "/github_cli.rs"));
use serde_json::{Value, json};
use std::path::Path;
use witchup_core::{
    reports::plan::{self, Config},
    saved,
    worktrees::patrol::{self, Policy},
};

fn label(p: &Path) -> String {
    p.to_string_lossy().trim_start_matches(r"\\?\").to_string()
}
fn inspect(d: &Desktop, config: &Config, execute: bool) -> Vec<String> {
    let mut lines = Vec::new();
    let live = || {
        let j = d.job.lock().unwrap();
        d.local_task.idle()
            && !j.quitting
            && !j.paused
            && j.patrol.config == *config
            && (!execute || j.patrol.config.recycle)
    };
    let Ok(mut choices) = saved::list(&d.dir) else {
        return vec!["无法读取常用目录，已跳过".into()];
    };
    choices.sort_by_key(|c| c.label.as_ref().map(String::len));
    let mut scopes = Vec::<PathBuf>::new();
    for choice in choices {
        if !live() {
            lines.push("已暂停或设置变化".into());
            break;
        }
        let mut scope = PathBuf::new();
        let Ok(_grant) = saved::authorize(&d.dir, choice.id, false, |path| {
            scope = path.into();
            true
        }) else {
            lines.push("常用目录授权已变化，已跳过".into());
            continue;
        };
        let Ok(scope) = scope.canonicalize() else {
            lines.push("目录不可用".into());
            continue;
        };
        if scopes.iter().any(|parent| scope.starts_with(parent)) {
            continue;
        }
        let (repos, skipped) = match patrol::discover(&scope, live) {
            Ok(v) => v,
            Err(e) => {
                lines.push(e);
                continue;
            }
        };
        if skipped > 0 {
            lines.push(format!("{} · 跳过 {skipped} 个不可读目录", label(&scope)));
        }
        for repo in repos {
            if !live() {
                break;
            }
            let policy = match Policy::detect(choice.id, &scope, &repo) {
                Ok(p) => p,
                Err(e) => {
                    lines.push(format!("{} · {e}", label(&repo)));
                    continue;
                }
            };
            lines.push(format!("{} → {}", label(&repo), policy.target));
            match patrol::run_checked(&d.dir, &policy, &scope, execute, GH_PIN, live) {
                Ok(rows) => lines.extend(rows),
                Err(e) => lines.push(format!("保留 · {e}")),
            }
        }
        scopes.push(scope);
    }
    if lines.is_empty() {
        lines.push("常用目录中未发现 Git 主仓库".into());
    }
    lines
}
fn perform(d: &Desktop, cfg: &Config) -> Vec<String> {
    let mut rows = inspect(d, cfg, true);
    let when = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    rows.insert(0, format!("@{when}"));
    if patrol::log(&d.dir, Some(&rows)).is_err() {
        rows.push("未能记录本次巡检".into())
    }
    rows
}
pub(super) fn schedule(d: &Arc<Desktop>) -> bool {
    let Ok(_lock) = d.candidates.try_lock() else {
        return false;
    };
    let cfg = d.job.lock().unwrap().patrol.config.clone();
    if !cfg.recycle || !cfg.enabled() || cfg.roots.is_empty() {
        return false;
    }
    perform(d, &cfg);
    true
}
#[tauri::command]
pub async fn worktree_patrol(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    action: String,
) -> Result<Value, String> {
    let d = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || run(&d, &window, &action))
        .await
        .map_err(|_| "工作树检查中断")?
}
fn run(d: &Desktop, w: &tauri::WebviewWindow, action: &str) -> Result<Value, String> {
    let visible = || product_enabled() && w.label() == "main" && w.is_visible().unwrap_or(false);
    if !visible() {
        return Err("窗口不可用".into());
    }
    let mut cfg = d.job.lock().unwrap().patrol.config.clone();
    let original = cfg.clone();
    match action {
        "read" => {}
        "history" => {
            return Ok(
                json!({"enabled":cfg.recycle,"history":patrol::history(&d.dir).map_err(|_|"无法读取删除记录")?}),
            );
        }
        "disable" => cfg.recycle = false,
        "enable" => {
            if !cfg.enabled() || cfg.roots.is_empty() || d.job.lock().unwrap().paused {
                return Err("请先开启自动巡检".into());
            }
            if !visible()
                || !cleanup::confirm_action(
                    w,
                    "开启后每小时检查全部常用目录（包括新增目录），永久删除已合并且空闲的临时工作目录，包括可重建的依赖。回收成功后同时删除已合并到本地集成分支的临时分支。主目录和远端分支保留。仅在可信目录中启用。需要时会向 GitHub 和已关联的 Hub 核对交付状态。",
                    windows_sys::w!("开启自动删除 Worktree？"),
                )
            {
                return Err("已取消".into());
            }
            cfg.recycle = true;
        }
        _ => return Err("不支持的操作".into()),
    }
    if cfg != original {
        let mut j = d.job.lock().unwrap();
        if j.patrol.config != original || j.quitting || !visible() {
            return Err("设置已变化，请刷新".into());
        }
        plan::persist(&d.dir, Some(&cfg)).map_err(|_| "保存失败")?;
        j.patrol.config = cfg.clone();
        j.sequence += 1;
    }
    Ok(json!({"enabled":cfg.recycle}))
}
