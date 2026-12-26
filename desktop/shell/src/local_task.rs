use super::*;
use std::sync::atomic::{AtomicU64, Ordering};
use wumode_core::edits::task::TaskTree;

#[derive(Default)]
pub(super) struct Scope {
    generation: AtomicU64,
    current: Mutex<Option<(u64, bool, TaskTree)>>,
}
impl Scope {
    pub(super) fn idle(&self) -> bool {
        self.current.try_lock().is_ok_and(|task| task.is_none())
    }
    pub fn stop(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        if let Ok(mut slot) = self.current.try_lock() {
            *slot = None
        }
    }
}
#[derive(serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    Codex {
        id: u64,
        prompt: String,
    },
    Dsh {
        id: u64,
        prompt: String,
    },
    Agy {
        id: u64,
        prompt: String,
    },
    Grok {
        id: u64,
        prompt: String,
    },
    Codebuddy {
        id: u64,
        prompt: String,
    },
    LatestCodex,
    Install {
        id: u64,
    },
    RemoveTree {
        id: u64,
    },
    ReviewStale,
    Begin {
        task: bool,
    },
    Edit {
        id: u64,
        name: String,
        action: String,
        text: String,
        source: Option<[u8; 16]>,
    },
}
#[derive(Serialize)]
pub struct Reply {
    id: u64,
    message: String,
    ended: bool,
}
#[tauri::command]
pub fn end_local_task(state: State<Arc<Desktop>>, window: tauri::WebviewWindow) {
    if window.label() == "main" {
        state.local_task.stop()
    }
}
#[tauri::command]
pub async fn local_task(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    request: Request,
) -> Result<Reply, String> {
    if !crate::product_enabled() || window.label() != "main" {
        return Err("仅限受信主窗口".into());
    }
    let d = state.inner().clone();
    let epoch = d.local_task.generation.load(Ordering::Acquire);
    tauri::async_runtime::spawn_blocking(move || evaluate(d, window, request, epoch))
        .await
        .map_err(|_| "任务中断")?
}
fn evaluate(
    d: Arc<Desktop>,
    window: tauri::WebviewWindow,
    request: Request,
    epoch: u64,
) -> Result<Reply, String> {
    let scope = &d.local_task;
    let mut slot = scope.current.try_lock().map_err(|_| "另有操作进行中")?;
    let live = || {
        scope.generation.load(Ordering::Acquire) == epoch
            && window.is_visible().unwrap_or(false)
            && d.job.lock().is_ok_and(|j| !j.paused && !j.quitting)
    };
    let confirm = |msg: &str| {
        live()
            && cleanup::confirm_action(&window, msg, "本机任务 · 核对授权")
            && live()
    };
    if !live() {
        return Err("授权已结束".to_owned());
    }
    match request {
        Request::LatestCodex => {
            let message =
                TaskTree::latest_codex(&d.dir).unwrap_or_else(|_| "没有可读取的工作树回答".into());
            if !live() {
                return Err("窗口已关闭".into());
            }
            Ok(Reply {
                id: epoch,
                message,
                ended: true,
            })
        }
        Request::Install { id }
        | Request::RemoveTree { id }
        | Request::Codex { id, .. }
        | Request::Dsh { id, .. }
        | Request::Agy { id, .. }
        | Request::Grok { id, .. }
        | Request::Codebuddy { id, .. } => {
            let active = || live() && d.job.lock().is_ok_and(|j| !j.delegated());
            if id != epoch || !active() || slot.as_ref().is_none_or(|(key, _, _)| *key != id) {
                return Err("任务已变化或仍在使用".into());
            }
            let (key, task, tree) = slot.take().ok_or("任务已结束")?;
            if matches!(request, Request::RemoveTree { .. }) {
                let removed = tree
                    .remove(&d.dir, confirm, active)
                    .map_err(|_| "请核对工作树是否占用或已变化")?;
                let message = if removed {
                    "已移除独立工作树，分支保留"
                } else {
                    "已取消，工作树和分支保留"
                };
                return Ok(Reply {
                    id,
                    message: message.into(),
                    ended: true,
                });
            }
            let message = match request {
                Request::Codex { prompt, .. } => tree
                    .codex(&d.dir, &prompt, confirm, active)
                    .map_err(|_| "调用未确认，请核对本机工作树")?,
                Request::Dsh { prompt, .. } => tree
                    .dsh(&d.dir, &prompt, confirm, active)
                    .map_err(|_| "调用未确认，请核对本机工作树")?,
                Request::Agy { prompt, .. } => tree
                    .agy(&d.dir, &prompt, confirm, active)
                    .map_err(|_| "调用未确认，请核对本机工作树")?,
                Request::Grok { prompt, .. } => tree
                    .grok(&d.dir, &prompt, confirm, active)
                    .map_err(|_| "调用未确认，请核对本机工作树")?,
                Request::Codebuddy { prompt, .. } => tree
                    .codebuddy(&d.dir, &prompt, confirm, active)
                    .map_err(|_| "调用未确认，请核对本机工作树")?,
                _ => tree
                    .install(confirm, active)
                    .map_err(|_| "依赖安装未确认")?,
            };
            if task && active() {
                *slot = Some((key, task, tree))
            }
            Ok(Reply {
                id,
                message,
                ended: !task,
            })
        }
        Request::ReviewStale => {
            if slot.is_some() {
                return Err("请先结束上一次任务".into());
            }
            let repo = rfd::FileDialog::new().set_parent(&window)
                .set_title(crate::language::text("选择可信的 Git 主仓库核对失效登记"))
                .pick_folder()
                .ok_or("已取消")?;
            let active = || live() && d.job.lock().is_ok_and(|j| !j.delegated());
            if !active()
                || !confirm(&format!(
                    "检查 {} 的工作树登记？仅处理同卷、父目录可访问、登记超过七天且目录缺失的候选。逐一确认。",
                    repo.display()
                ))
            {
                return Err("已取消".into());
            }
            let count = wumode_core::edits::task::stale::review(&d.dir, &repo, active, confirm)
                .map_err(|_| "登记变化或无法核对，请检查备份")?;
            Ok(Reply {
                id: epoch,
                message: format!("已移出 {count} 条登记，保留分支和登记备份"),
                ended: true,
            })
        }
        Request::Begin { task } => {
            if slot.as_ref().is_some_and(|(key, _, _)| *key == epoch) {
                return Err("请先结束上一次任务".into());
            }
            *slot = None;
            let repo = rfd::FileDialog::new().set_parent(&window)
                .set_title(crate::language::text("选择可信的 Git 主仓库"))
                .pick_folder()
                .ok_or("已取消")?;
            let parent = rfd::FileDialog::new().set_parent(&window)
                .set_title(crate::language::text("选择存放目录。仓内仅支持 .wumode/worktrees，专用于委托建树"))
                .pick_folder()
                .ok_or("已取消")?;
            if parent == repo.join(".wumode").join("worktrees")
                || parent == repo.join(".witchup").join("worktrees")
            {
                if !confirm(&format!(
                    "仅在以下仓内目录创建独立受托工作树并记录归属？本次不授权编辑或删除。\n{}",
                    parent.display()
                )) {
                    return Err("已取消".into());
                }
                let path = TaskTree::prepare_delegated(&d.dir, &repo, confirm, live)
                    .map_err(|_| "建树或归属核验未完成，已保留现有目录和分支")?;
                return Ok(Reply {
                    id: epoch,
                    message: format!(
                        "已创建 {}。仅在后续委托和交付均核实后才可清理",
                        path.display()
                    ),
                    ended: true,
                });
            }
            let policy = if task {
                "本次任务期间允许，最长 15 分钟"
            } else {
                "仅允许一次文件操作"
            };
            if !confirm(&format!(
                "允许检查可信本机仓库和建立独立工作树？\n{}\n{}\n{policy}。仅限此窗口和新树。模型调用、安装和手动编辑另行确认。",
                repo.display(),
                parent.display()
            )) {
                return Err("已拒绝".into());
            }
            let tree = TaskTree::prepare(&d.dir, &repo, &parent, confirm, live).map_err(
                |_| "建树未确认。请检查仓库、目录权限和 Git 登记。已建立的分支和目录会保留。",
            )?;
            let message = format!("{} · {policy}", tree.path().display());
            let id = scope
                .generation
                .compare_exchange(epoch, epoch + 1, Ordering::SeqCst, Ordering::SeqCst)
                .map_err(|_| "已取消，检查 Git 登记")?
                + 1;
            *slot = Some((id, task, tree));
            Ok(Reply {
                id,
                message,
                ended: false,
            })
        }
        Request::Edit {
            id,
            name,
            action,
            text,
            source,
        } => {
            if id != epoch {
                return Err("旧任务已失效".into());
            }
            let (key, task, tree) = slot.take().ok_or("任务已结束")?;
            if key != id {
                return Err("任务已变化".into());
            }
            let origin = || -> Result<String, String> {
                let Some(cursor) = source else {
                    return Ok(String::new());
                };
                if action == "remove" || text.is_empty() || text.len() > 65536 {
                    return Err("不能引用此结果".into());
                }
                let saved = wumode_core::tools::proposal::selected(&d.dir, cursor)
                    .map_err(|_| "结果不可用")?;
                if saved.pending || saved.answer != text || saved.cursor != cursor {
                    return Err("结果已变化或回执尚未送达".into());
                }
                Ok(format!(
                    "仅将 {} 已完成的回答作为文本，不继承原任务权限。\n项目 {}\n工单 {}\n请求 {}\n",
                    saved.tool, saved.project, saved.ticket, saved.request
                ))
            };
            let label = origin()?;
            let approve = |msg: &str| {
                confirm(&format!("{label}{msg}")) && origin().is_ok_and(|new| new == label)
            };
            let result = tree.edit(&d.dir, &name, &action, &text, approve, live);
            if task && live() {
                *slot = Some((key, task, tree))
            }
            let message = result
                .map_err(|_| "操作未确认。请检查路径、内容、权限、工作树或备份，勿自动重试。")?;
            Ok(Reply {
                id,
                message,
                ended: !task,
            })
        }
    }
}
