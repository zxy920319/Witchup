use super::*;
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
    for p in &config.worktrees {
        let live = || {
            let j = d.job.lock().unwrap();
            !j.quitting
                && !j.paused
                && j.patrol.config == *config
                && (!execute || j.patrol.config.recycle)
        };
        if !live() {
            break;
        }
        let mut scope = PathBuf::new();
        let grant = saved::authorize(&d.dir, p.root, false, |path| {
            scope = path.into();
            true
        });
        let name = p.repo.file_name().unwrap_or_default().to_string_lossy();
        lines.push(format!("{} → {}", name, p.target));
        if !config.roots.iter().any(|r| r.id == p.root) || grant.is_err() {
            lines.push("常用目录授权已变化".into());
            continue;
        }
        match patrol::run(&d.dir, p, &scope, execute, live) {
            Ok(rows) => lines.extend(rows),
            Err(e) => lines.push(format!("保留 · {e}")),
        }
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
    if !cfg.recycle || !cfg.enabled() || cfg.worktrees.is_empty() {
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
    target: Option<String>,
    index: Option<usize>,
) -> Result<Value, String> {
    let d = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || run(&d, &window, &action, target, index))
        .await
        .map_err(|_| "工作树检查中断")?
}
fn run(
    d: &Desktop,
    w: &tauri::WebviewWindow,
    action: &str,
    target: Option<String>,
    index: Option<usize>,
) -> Result<Value, String> {
    let visible = || product_enabled() && w.label() == "main" && w.is_visible().unwrap_or(false);
    if !visible() {
        return Err("窗口不可用".into());
    }
    let _guard = d
        .candidates
        .try_lock()
        .map_err(|_| "正在巡检，请稍后重试")?;
    let mut cfg = d.job.lock().unwrap().patrol.config.clone();
    let original = cfg.clone();
    let mut rows = Vec::new();
    if action != "read" && !cfg.enabled() {
        return Err("请先开启自动巡检".into());
    }
    let confirm = |msg: &str| {
        visible() && cleanup::confirm_action(w, msg, windows_sys::w!("工作树自动回收")) && visible()
    };
    match action {
        "read" => {}
        "add" => {
            let target = target.unwrap_or_default().trim().to_owned();
            let path = rfd::FileDialog::new()
                .set_title("选择常用目录中的可信 Git 主仓库")
                .pick_folder()
                .ok_or("已取消选择")?;
            let choices = saved::list(&d.dir).map_err(|_| "无法读取目录")?;
            let root = choices
                .iter()
                .filter(|c| cfg.roots.iter().any(|r| r.id == c.id))
                .find(|c| c.label.as_ref().is_some_and(|s| path.starts_with(s)))
                .ok_or("请先将仓库或上级目录加入常用目录")?;
            let scope = root.label.as_deref().ok_or("目录失效")?;
            let _grant = saved::authorize(&d.dir, root.id, false, |s| s == scope)
                .map_err(|_| "请重新选择常用目录")?;
            let pol = Policy::register(root.id, Path::new(scope), &path, target)?;
            if !confirm(&format!(
                "仓库 {}\n本地集成分支 {}\n检查范围 {}\n在此范围内检查该仓库的附加工作树，包含其他工具创建的工作树。仅添加你信任的仓库。\n保存后自动删除保持关闭。",
                label(&pol.repo),
                pol.target,
                scope
            )) {
                return Err("已取消".into());
            }
            cfg.worktrees.retain(|v| v.repo != pol.repo);
            cfg.worktrees.push(pol);
            cfg.recycle = false;
        }
        "forget" => {
            let i = index
                .filter(|i| *i < cfg.worktrees.len())
                .ok_or("项目已变化")?;
            cfg.worktrees.remove(i);
            if cfg.worktrees.is_empty() {
                cfg.recycle = false
            }
        }
        "disable" => cfg.recycle = false,
        "enable" | "now" => {
            if cfg.worktrees.is_empty() || action == "now" && !cfg.recycle {
                return Err("请先添加项目并开启回收".into());
            }
            let list = cfg
                .worktrees
                .iter()
                .map(|p| format!("{} → {}", label(&p.repo), p.target))
                .collect::<Vec<_>>()
                .join("\n");
            let mode = if action == "now" {
                "立即执行一次"
            } else {
                "开启后按小时执行，重启后继续"
            };
            if !confirm(&format!(
                "{mode}\n{list}\n仅以所选本地分支为准。永久移除范围内已合入、空闲且干净的附加工作树，包括以后创建的工作树。保留分支。Hub 项目仍按工单流程处理。"
            )) {
                return Err("已取消".into());
            }
            cfg.recycle = true;
        }
        "preview" => rows = inspect(d, &cfg, false),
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
    if action == "now" {
        rows = perform(d, &cfg)
    }
    let projects: Vec<_> = cfg
        .worktrees
        .iter()
        .map(|p| json!({"repo":label(&p.repo),"target":p.target}))
        .collect();
    Ok(
        json!({"enabled":cfg.recycle,"projects":projects,"rows":rows,"history":patrol::log(&d.dir,None).unwrap_or_default()}),
    )
}
