use super::*;
#[path = "workspace_cleanup.rs"]
pub(crate) mod headless;
use wumode_core::worktrees::patrol::review::{self, workspace::projects};
include!(concat!(env!("OUT_DIR"), "/github_cli.rs"));
use serde_json::{Value, json};
use std::path::Path;
use std::time::{Duration, Instant};
use wumode_core::{
    reports::plan::{self, Config},
    saved,
    worktrees::patrol::{self, Policy},
};

fn label(p: &Path) -> String {
    p.to_string_lossy().trim_start_matches(r"\\?\").to_string()
}
pub(super) static NEXT: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);
static PROGRESS: Mutex<Option<Value>> = Mutex::new(None);
static APPDATA_PREVIEW: Mutex<Vec<Value>> = Mutex::new(Vec::new());

fn appdata_message(rows: &[Value], tokens: &[String]) -> Result<String, String> {
    let mut paths = Vec::new();
    let mut size = 0;
    for token in tokens {
        let row = rows.iter().find(|r| r["token"] == *token).ok_or("预览已变化，请复扫")?;
        let path = row["path"].as_str().ok_or("路径无效")?;
        if paths.contains(&path) {
            return Err("重复选择".into());
        }
        paths.push(path);
        size += row["estimate"].as_u64().ok_or("容量未知")?;
    }
    let message = format!(
        "处理所选 {} 项，预计释放 {:.2} GiB。盘点库只整理空闲页，其他所选产物将永久删除。\n\n{}",
        paths.len(), size as f64 / 1073741824., paths.join("\n")
    );
    if paths.is_empty() || message.encode_utf16().count() > 1800 {
        return Err("请选择较少的项目，分批核对路径".into());
    }
    Ok(message)
}
struct Scanning;
impl Drop for Scanning {
    fn drop(&mut self) {
        *PROGRESS.lock().unwrap() = None;
    }
}

const CONFIRM_TTL: Duration = Duration::from_secs(300);
#[derive(Debug)]
struct ConfirmIntent {
    id: String,
    action: String,
    tokens: Vec<String>,
    expected: String,
    created: Instant,
}
static CONFIRM: Mutex<Option<ConfirmIntent>> = Mutex::new(None);
static CONFIRM_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn remember_confirm(action: &str, tokens: &[String], expected: &str) -> String {
    let id = format!(
        "workspace-{}",
        CONFIRM_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    );
    *CONFIRM.lock().unwrap() = Some(ConfirmIntent {
        id: id.clone(),
        action: action.to_string(),
        tokens: tokens.to_vec(),
        expected: expected.to_string(),
        created: Instant::now(),
    });
    id
}

fn take_confirm(id: &str) -> Result<ConfirmIntent, String> {
    let mut slot = CONFIRM.lock().unwrap();
    let expired = slot
        .as_ref()
        .is_some_and(|intent| intent.created.elapsed() > CONFIRM_TTL);
    if expired {
        *slot = None;
    }
    match slot.as_ref() {
        Some(intent) if intent.id == id => Ok(slot.take().expect("checked intent")),
        Some(_) => Err("确认已失效，请重新核对后再试。".into()),
        None if expired => Err("确认已过期，请关闭后重新核对。".into()),
        None => Err("确认已失效，请重新核对后再试。".into()),
    }
}

fn cancel_confirm(id: &str) -> bool {
    let mut slot = CONFIRM.lock().unwrap();
    if slot.as_ref().is_some_and(|intent| intent.id == id) {
        *slot = None;
        true
    } else {
        false
    }
}

fn row_bytes(row: &Value) -> u64 {
    row["facts"]["estimate"]
        .as_u64()
        .or_else(|| row["size"]["bytes"].as_u64())
        .or_else(|| row["facts"]["bytes"].as_u64())
        .unwrap_or(0)
}

fn confirm_item(row: &Value) -> Value {
    json!({
        "path": row["path"].clone(),
        "branch": row["branch"].clone(),
        "target": row["target"].clone(),
        "kind": row["kind"].clone(),
        "external":row["external"],
        "merge": row["merge"].clone(),
        "modified": row["modified"].clone(),
        "ignored": row["ignored"].clone(),
        "bytes": row_bytes(row),
        "estimate": row["facts"]["estimate"].clone(),
        "files": row["facts"]["selectedFiles"].as_u64().or_else(||row["facts"]["files"].as_u64()),
        "local": row["facts"]["local"].clone(),
        "localBytes": row["facts"]["localBytes"].clone(),
        "outputs": if row["artifact"] == true { &row["releaseFiles"] } else { &row["outputs"] },
        "retention": if row["artifact"] == true { row["reason"].as_str() } else { None },
    })
}

#[allow(clippy::too_many_arguments)]
fn confirmation_json(
    id: String,
    action: &str,
    title: String,
    confirm_label: &str,
    message: &str,
    rows: &[Value],
    lose: &str,
    keep: &[&str],
    recovery: &str,
    warning: &str,
) -> Value {
    json!({
        "id": id,
        "action": action,
        "title": title,
        "confirmLabel": confirm_label,
        "message": message,
        "items": rows.iter().map(confirm_item).collect::<Vec<_>>(),
        "count": rows.len(),
        "totalBytes": rows.iter().map(row_bytes).sum::<u64>(),
        "lose": lose,
        "keep": keep,
        "recovery": recovery,
        "warning": warning,
        "expiresInSeconds": CONFIRM_TTL.as_secs(),
    })
}

fn directory_authorized(state: &Path, dir: &Path) -> bool {
    saved::list(state).is_ok_and(|choices| {
        choices.into_iter().any(|choice| {
            saved::authorize(state, choice.id, false, |root| {
                Path::new(root)
                    .canonicalize()
                    .is_ok_and(|root| dir.starts_with(root))
            })
            .is_ok()
        })
    })
}

fn selection_message(rows: &[Value], pending: bool) -> Result<String, String> {
    let count = rows.len();
    let git = rows.iter().filter(|v| v["kind"].is_null()).count();
    let copies = rows.iter().filter(|v| v["kind"] == "临时项目副本").count();
    let artifacts = rows.iter().filter(|v| v["artifact"] == true).count();
    let bytes = rows.iter().map(row_bytes).sum::<u64>();
    let warning = if pending {
        if rows.iter().any(|r| r["facts"].is_null()) {
            return Err("存在未核实的目录，请逐项确认".into());
        }
        format!(
            "可能永久丢失未提交或独有文件。保留 Git 分支。请逐项核对以下路径，路径过多时请分批选择。\n{}",
            rows.iter()
                .filter_map(|r| r["path"].as_str())
                .collect::<Vec<_>>()
                .join("\n")
        )
    } else {
        let npm = if rows.iter().any(|r| r["kind"] == "npm 依赖") {
            "npm 依赖需联网运行 npm ci 恢复，包内改动会丢失。"
        } else {
            ""
        };
        format!("只处理勾选项，保留本地与远端分支。{npm}")
    };
    let amount = if bytes >= 1073741824 {
        format!("{:.1} GiB", bytes as f64 / 1073741824.)
    } else {
        format!("{:.2} MiB", bytes as f64 / 1048576.)
    };
    let message = format!(
        "清理 {count} 项，估算约 {amount}？\nGit 工作树 {git} 个，临时副本 {copies} 个，开发缓存 {} 个，历史产物 {artifacts} 组。\n{warning}\n操作无法撤销。",
        count - git - copies - artifacts
    );
    if message.encode_utf16().count() > 1800 {
        return Err("请减少选择数量，以便完整核对路径".into());
    }
    Ok(message)
}
fn inspect(d: &Desktop, config: &Config, execute: bool) -> Vec<String> {
    inspect_mode(d, config, execute, false)
}
fn inspect_mode(d: &Desktop, config: &Config, execute: bool, scheduled: bool) -> Vec<String> {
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
    let _scanning = Scanning;
    let mut seen = Vec::new();
    let mut authorized = Vec::new();
    let mut scopes = Vec::<PathBuf>::new();
    let total = choices.len();
    let mut skipped_roots = 0;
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
            skipped_roots += 1;
            lines.push("常用目录授权已变化，已跳过".into());
            continue;
        };
        let Ok(scope) = scope.canonicalize() else {
            skipped_roots += 1;
            lines.push("目录不可用".into());
            continue;
        };
        authorized.push((choice.id, scope, _grant));
    }
    let roots = authorized
        .iter()
        .map(|(_, scope, _)| scope.clone())
        .collect::<Vec<_>>();
    for (index, (id, scope, _grant)) in authorized.iter().enumerate() {
        if !live() {
            break;
        }
        *PROGRESS.lock().unwrap() = Some(
            json!({"done":index,"total":roots.len(),"repos":seen.len(),"folder":scope.file_name().unwrap_or_default().to_string_lossy()}),
        );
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
            let policy = match Policy::detect(*id, scope, &repo) {
                Ok(p) => p,
                Err(e) => {
                    if review::unresolved(&d.dir, scope, &repo, &e).is_ok() {
                        seen.push(repo.clone())
                    } else {
                        lines.push(format!("{} · 登记不可读取", label(&repo)));
                    }
                    lines.push(format!("{} · {e}", label(&repo)));
                    continue;
                }
            };
            lines.push(format!("{} → {}", label(&repo), policy.target));
            match patrol::run_scoped(&d.dir, &policy, scope, execute, GH_PIN, &roots, true, live) {
                Ok(rows) => {
                    seen.push(repo);
                    lines.extend(rows)
                }
                Err(e) => lines.push(format!("保留 · {e}")),
            }
        }
        scopes.push(scope.clone());
    }
    if live() {
        *PROGRESS.lock().unwrap() = Some(
            json!({"done":total,"total":total,"repos":seen.len(),"folder":"临时副本与开发缓存"}),
        );
        match review::workspace::scan(&d.dir, &roots, execute, live) {
            Ok(more) => {
                lines.extend(more);
                if scheduled && live() {
                    match review::workspace::budget::patrol(&d.dir, &roots, &live) {
                        Ok(notes) => lines.extend(notes),
                        Err(e) => lines.push(format!("缓存预算检查失败 · {e}")),
                    }
                    if skipped_roots == 0 && live() {
                        match projects::policy::patrol(&d.dir, &roots, &live, &lines) {
                            Ok(more) => lines.extend(more),
                            Err(e) => lines.push(format!("项目巡检失败 · {e}")),
                        }
                    }
                }
            }
            Err(e) => lines.push(format!("未完成 Workspace 检查 · {e}")),
        }
    }
    if live() {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let removed = lines.iter().filter(|s| s.contains(" · 已移除，")).count();
        let execute = execute || removed > 0;
        let summary = json!({"time":now,"repos":seen.len(),"roots":total,"skipped":skipped_roots,"removed":removed,"execute":execute});
        if review::finish_scan(&d.dir, &seen, summary).is_err() {
            lines.push("扫描汇总保存失败".into())
        }
    } else {
        lines.push("未完成，请检查巡检是否暂停或设置是否变化".into())
    }
    if lines.is_empty() {
        lines.push("常用目录中未发现 Git 主仓库".into());
    }
    lines
}
fn perform(d: &Desktop, cfg: &Config) -> Vec<String> {
    let mut rows = inspect_mode(d, cfg, cfg.recycle, true);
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
pub(super) fn schedule(d: &Arc<Desktop>, notice: &mut Option<String>) -> bool {
    let Ok(_lock) = d.candidates.try_lock() else {
        return false;
    };
    let cfg = d.job.lock().unwrap().patrol.config.clone();
    if !cfg.enabled() || cfg.roots.is_empty() {
        return false;
    }
    if d.job.lock().unwrap().paused {
        return false;
    }
    let rows = patrol::cleanup_task(false, || perform(d, &cfg));
    let removed = rows.iter().filter(|s| s.contains(" · 已移除，")).count();
    let pending = review::new_alerts(&d.dir).unwrap_or_default();
    let alerts = rows
        .iter()
        .filter(|s| s.starts_with("缓存预算提醒 · "))
        .count();
    if pending > 0 || removed > 0 || alerts > 0 {
        *notice = Some(format!(
            "本次回收 {removed} 项，新增 {pending} 个待确认项，{alerts} 个项目触发缓存预算提醒。请在「需处理」中查看工作区待确认项。"
        ));
    }
    true
}
fn selectable(v: &Value, pending: bool) -> bool {
    v[if pending { "pending" } else { "eligible" }] == true
        && v["protected"] != true
        && v["held"] != true
        && v["active"] != true
        && v["registration"] != true
        && (pending || v["pending"] != true)
}
fn selected_rows(panel: &Value, tokens: &[String], pending: bool) -> Result<Vec<Value>, String> {
    let mut seen = Vec::<PathBuf>::new();
    if tokens.is_empty() {
        return Err("请选择目录".into());
    }
    let items = panel["items"].as_array().ok_or("没有可用的扫描结果")?;
    tokens
        .iter()
        .map(|t| {
            let v = items
                .iter()
                .find(|r| r["token"] == *t && selectable(r, pending))
                .ok_or("选择已变化，刷新后重试")?;
            if pending && v["kind"].is_null() {
                if v["reason"] == "尚未合入" || v["facts"]["nested"] == true || v["facts"].is_null()
                {
                    return Err("工作树尚未合入、含嵌套仓库或无法核验，请逐项检查".into());
                }
                if tokens.len() > 1
                    && (v["modified"] != 0 || v["ignored"] != 0 || v["facts"]["local"] != 0)
                {
                    return Err(
                        "工作树含本地修改、暂存、未跟踪或忽略文件。请单独核对，不能批量丢弃。"
                            .into(),
                    );
                }
            }
            let path = PathBuf::from(
                v["path"]
                    .as_str()
                    .ok_or("目录失效")?
                    .replace('/', "\\")
                    .to_lowercase(),
            );
            if seen
                .iter()
                .any(|other| path.starts_with(other) || other.starts_with(&path))
            {
                return Err("重复目录或父子目录重叠，请分别选择".into());
            }
            seen.push(path);
            Ok(v.clone())
        })
        .collect()
}
fn workspace_live(d: &Desktop, visible: &impl Fn() -> bool) -> bool {
    // is_visible can synchronously wait for the UI thread, which needs job
    // for snapshot(). Check it first, then sample the current job state.
    if !visible() {
        return false;
    }
    let j = d.job.lock().unwrap();
    !j.quitting && !j.paused && d.local_task.idle()
}

#[test]
fn visibility_can_service_snapshot_without_waiting_for_job() {
    let tmp = tempfile::tempdir().unwrap();
    let d = Desktop::local(tmp.path().to_owned());
    // Simulate the synchronous UI callback servicing snapshot while a scan waits.
    // try_lock reports the historical deadlock without hanging the test process.
    let visible = || d.job.try_lock().is_ok();
    assert!(workspace_live(&d, &visible), "snapshot blocked by scan");
    assert!(!workspace_live(&d, &|| false));
    assert!(!workspace_live(&d, &|| {
        d.job.try_lock().unwrap().paused = true;
        true
    }));
    d.job.lock().unwrap().paused = false;
    assert!(!workspace_live(&d, &|| {
        d.job.try_lock().unwrap().quitting = true;
        true
    }));
}

fn run_selection(
    d: &Desktop,
    rows: &[Value],
    pending: bool,
    visible: &impl Fn() -> bool,
) -> wumode_core::Result<Value> {
    let state = &d.dir;
    let live = || workspace_live(d, visible);
    let _progress = Scanning;
    let mut removed = 0;
    let mut bytes = 0u64;
    let mut skips = vec![];
    let mut failures = vec![];
    let mut scopes = vec![];
    for c in saved::list(state)? {
        let mut path = PathBuf::new();
        if let Ok(pin) = saved::authorize(state, c.id, false, |root| {
            path = root.into();
            true
        }) {
            scopes.push((path.canonicalize()?, c.id, pin));
        }
    }
    scopes.sort_by_key(|(p, _, _)| p.components().count());
    for (i, row) in rows.iter().enumerate() {
        let path = row["path"].as_str().ok_or("目录失效")?;
        let token = row["token"].as_str().ok_or("快照失效")?;
        *PROGRESS.lock().unwrap() =
            Some(json!({"done":i,"total":rows.len(),"folder":path,"cleaning":true}));
        let attempt = || -> wumode_core::Result<()> {
            if !live() {
                return Err("已暂停或任务占用".into());
            }
            let dir = Path::new(path).canonicalize()?;
            let repo = Path::new(row["repo"].as_str().ok_or("项目失效")?).canonicalize()?;
            // Reauthorize the current saved root for every item. Keep the grant
            // pinned across removal and reject a selected root or its ancestor.
            if scopes.iter().any(|(root, _, _)| root.starts_with(&dir)) {
                return Err("常用目录本身及其父目录不可清理".into());
            }
            let (scope, id, _) = scopes
                .iter()
                .find(|(root, _, _)| {
                    dir.starts_with(root) && (row["external"] == true || repo.starts_with(root))
                })
                .ok_or("目录不在授权范围内")?;
            let _current = saved::authorize(state, *id, false, |p| {
                Path::new(p).canonicalize().is_ok_and(|v| v == *scope)
            })?;
            if row["external"] == true {
                if pending || row["kind"].is_string() {
                    return Err("外部检出须单独核验".into());
                }
                let (repo_scope, root_id, _) = scopes
                    .iter()
                    .find(|(root, _, _)| repo.starts_with(root))
                    .ok_or("主仓库授权失效")?;
                let _primary = saved::authorize(state, *root_id, false, |p| {
                    Path::new(p).canonicalize().is_ok_and(|v| v == *repo_scope)
                })?;
                let policy = Policy::detect(*root_id, repo_scope, &repo)?;
                patrol::selected_external(state, &policy, repo_scope, scope, row, live)?;
            } else if pending {
                let current = review::current(state, token)?;
                if !selectable(&current, true) {
                    return Err("已保护或已保留".into());
                }
                if current["kind"].is_null() {
                    review::check_discard(&current, rows.len() == 1)?;
                }
                if !review::manual(state, token, false, live, |_| {
                    live() && review::current(state, token).is_ok_and(|v| selectable(&v, true))
                })? {
                    return Err("已取消".into());
                }
            } else if row["kind"].is_string() {
                review::workspace::selected_scoped(state, row, scope, &live)?;
            } else {
                let policy = Policy::detect(*id, scope, &repo)?;
                patrol::selected_git(state, &policy, scope, GH_PIN, row, live)?;
            }
            Ok(())
        };
        match attempt() {
            Ok(()) => {
                removed += 1;
                bytes += row["facts"]["selectedBytes"]
                    .as_u64()
                    .or_else(|| row["facts"]["bytes"].as_u64())
                    .unwrap_or_default();
            }
            Err(e) => {
                let reason = e.to_string();
                let list = if patrol::selection_error(state, path, &reason)? {
                    &mut failures
                } else {
                    &mut skips
                };
                list.push(json!({"path":path,"reason":reason}));
            }
        }
    }
    Ok(json!({"removed":removed,"bytes":bytes,"skips":skips,"failures":failures}))
}
fn batch(
    d: &Desktop,
    w: &tauri::WebviewWindow,
    tokens: &[String],
    pending: bool,
) -> Result<Value, String> {
    let _lock = d
        .candidates
        .try_lock()
        .map_err(|_| "巡检正在运行，完成后再试")?;
    let visible = || product_enabled() && w.is_visible().unwrap_or(false);
    let panel = review::panel(&d.dir).map_err(|e| e.to_string())?;
    let rows = selected_rows(&panel, tokens, pending)?;
    if d.job.lock().unwrap().paused || !d.local_task.idle() {
        return Err("巡检已暂停或有任务正在运行".into());
    }
    let mut message = selection_message(&rows, pending)?;
    if !pending {
        for row in &rows {
            message.push('\n');
            message.push_str(row["path"].as_str().ok_or("目录失效")?);
        }
        if message.encode_utf16().count() > 1800 {
            return Err("请分批选择，以便完整核对路径".into());
        }
    }
    let action_label = if pending {
        "永久删除所选目录"
    } else {
        "清理所选目录"
    };
    let result = rfd::MessageDialog::new()
        .set_parent(w)
        .set_title(if pending {
            "确认永久删除所选目录？"
        } else {
            "确认清理所选目录？"
        })
        .set_description(message)
        .set_buttons(rfd::MessageButtons::OkCancelCustom(
            action_label.into(),
            "取消".into(),
        ))
        .show();
    let confirmed = match result {
        rfd::MessageDialogResult::Ok => true,
        rfd::MessageDialogResult::Custom(label) => label == action_label,
        _ => false,
    };
    if !visible() || !confirmed {
        return Ok(Value::Null);
    }
    patrol::cleanup_task(true, || run_selection(d, &rows, pending, &visible))
        .map_err(|e| e.to_string())
}

fn single_confirm_preview(
    d: &Desktop,
    visible: &impl Fn() -> bool,
    action: &str,
    token: &str,
) -> Result<Value, String> {
    let _lock = d
        .candidates
        .try_lock()
        .map_err(|_| "巡检正在运行，请稍后再试")?;
    let state = &d.dir;
    let row = review::current(state, token).map_err(|e| e.to_string())?;
    let dir = Path::new(row["path"].as_str().ok_or("路径不可用")?)
        .canonicalize()
        .map_err(|_| "目录不可用")?;
    if !directory_authorized(state, &dir) {
        return Err("请核对常用目录授权".into());
    }
    let only = action == "outputs";
    let mut preview_text = String::new();
    let done = review::manual(
        state,
        token,
        only,
        || visible() && d.local_task.idle() && !d.job.lock().unwrap().paused,
        |preview| {
            preview_text = preview.to_string();
            false
        },
    )
    .map_err(|e| e.to_string())?;
    if done || preview_text.is_empty() {
        return Err("无法生成确认预览，请刷新后重试".into());
    }
    let id = remember_confirm(action, &[token.to_string()], &preview_text);
    let rows = [row];
    if only {
        Ok(confirmation_json(
            id,
            "outputs",
            "仅清理构建产物？".into(),
            "清理构建产物",
            &preview_text,
            &rows,
            "仅列出的构建产物",
            &["工作树", "其他文件", "本地及远端分支"],
            "无法撤销；需要时只能重新生成",
            "只删除列出的构建目录，不会删除其他文件。",
        ))
    } else {
        let is_worktree = rows[0]["kind"].is_null();
        let (title, label, lose, keep, warning) = if is_worktree {
            (
                "永久删除这个工作树？",
                "永久删除工作树",
                "这个目录，以及其中未提交、未跟踪或被忽略的文件",
                vec!["本地分支", "远端分支", "未选中的目录"],
                "未提交的改动和本地独有文件无法恢复。",
            )
        } else {
            (
                "永久删除这个目录？",
                "永久删除目录",
                "这个目录及其中未提交或独有文件",
                vec!["未选中的目录"],
                "目录中的未提交或独有文件无法恢复。",
            )
        };
        Ok(confirmation_json(
            id,
            "remove",
            title.into(),
            label,
            &preview_text,
            &rows,
            lose,
            &keep,
            "无法撤销",
            warning,
        ))
    }
}

fn batch_confirm_preview(d: &Desktop, tokens: &[String], pending: bool) -> Result<Value, String> {
    let _lock = d
        .candidates
        .try_lock()
        .map_err(|_| "巡检正在运行，请稍后再试")?;
    let state = &d.dir;
    let panel = review::panel(state).map_err(|e| e.to_string())?;
    let rows = selected_rows(&panel, tokens, pending)?;
    if d.job.lock().unwrap().paused || !d.local_task.idle() {
        return Err("巡检已暂停或有任务正在运行".into());
    }
    let message = selection_message(&rows, pending)?;
    let (action, title, label, lose, keep) = if pending {
        (
            "discard",
            format!("永久删除这 {} 个目录？", rows.len()),
            "永久删除所选目录",
            "所选目录，以及其中未提交、未跟踪或独有文件",
            vec!["本地 Git 分支", "远端仓库", "未选中的目录"],
        )
    } else if rows.iter().any(|r| r["artifact"] == true) {
        (
            "clean",
            format!("清理这 {} 项？", rows.len()),
            "清理所选项",
            "历史产物只删除清单内的文件。其他勾选项按各自的清理规则处理",
            vec!["最新和回退安装包", "未核实的发布文件", "本地及远端分支"],
        )
    } else if rows.iter().all(|r| r["cache"] == true) {
        (
            "clean",
            format!("清理这 {} 项开发缓存？", rows.len()),
            "清理所选缓存",
            "仅删除通过复核的缓存文件，下次构建可能更慢",
            vec!["项目源码", "共享文件", "未知输出", "工作树和 Git 分支"],
        )
    } else {
        (
            "clean",
            format!("清理这 {} 个目录？", rows.len()),
            "清理所选目录",
            "只处理已勾选且通过复核的工作树和缓存，保留本地与远端分支",
            vec!["本地及远端分支", "待确认项", "受保护目录", "未选中的目录"],
        )
    };
    let id = remember_confirm(action, tokens, &message);
    Ok(confirmation_json(
        id,
        action,
        title,
        label,
        &message,
        &rows,
        lose,
        &keep,
        "无法撤销",
        if pending {
            "可能永久丢失未提交或独有文件。请核对下面列出的每一个目录。"
        } else {
            "只会处理复核通过的目录，但删除后无法撤销。"
        },
    ))
}

fn commit_confirmed(
    d: &Desktop,
    visible: &impl Fn() -> bool,
    intent: ConfirmIntent,
) -> Result<(Value, Vec<String>), String> {
    let state = &d.dir;
    let action = intent.action.clone();
    match action.as_str() {
        "remove" | "outputs" => {
            let _lock = d
                .candidates
                .try_lock()
                .map_err(|_| "巡检正在运行，请稍后再试")?;
            let only = action == "outputs";
            let token = intent.tokens.first().ok_or("请选择目录")?;
            let row = review::open_item(state, token).map_err(|e| e.to_string())?;
            let dir = Path::new(row["path"].as_str().ok_or("路径不可用")?)
                .canonicalize()
                .map_err(|_| "目录不可用")?;
            if !directory_authorized(state, &dir) {
                return Err("常用目录授权已变化，未删除".into());
            }
            let expected = intent.expected;
            let mut differs = false;
            let mut revoked = false;
            let done = patrol::cleanup_task(true, || {
                review::manual(
                    state,
                    token,
                    only,
                    || visible() && d.local_task.idle() && !d.job.lock().unwrap().paused,
                    |preview| {
                        if preview != expected {
                            differs = true;
                            return false;
                        }
                        if !directory_authorized(state, &dir) {
                            revoked = true;
                            return false;
                        }
                        true
                    },
                )
            })
            .map_err(|e| e.to_string())?;
            if differs {
                return Err("目录内容或状态已变化，请关闭后重新核对。".into());
            }
            if revoked {
                return Err("常用目录授权已变化，未删除".into());
            }
            if !done {
                return Err("状态已变化，未执行删除。".into());
            }
            let mut notes = vec![];
            if only {
                let cfg = d.job.lock().unwrap().patrol.config.clone();
                notes = inspect(d, &cfg, false);
            }
            Ok((Value::Null, notes))
        }
        "discard" | "clean" => {
            let _lock = d
                .candidates
                .try_lock()
                .map_err(|_| "巡检正在运行，请稍后再试")?;
            let pending = action == "discard";
            let panel = review::panel(state).map_err(|e| e.to_string())?;
            let rows = selected_rows(&panel, &intent.tokens, pending)?;
            if d.job.lock().unwrap().paused || !d.local_task.idle() {
                return Err("巡检已暂停或有任务正在运行".into());
            }
            if selection_message(&rows, pending)? != intent.expected {
                return Err("预览已变化，请重新选择".into());
            }
            let outcome = patrol::cleanup_task(true, || run_selection(d, &rows, pending, visible))
                .map_err(|e| e.to_string())?;
            Ok((outcome, vec![]))
        }
        _ => Err("未知确认操作".into()),
    }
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
                    "每小时巡检全部常用目录（包括新增目录）。永久删除已确认合并满 24 小时、没有后续工作的工作树及其中的任务产物，清理符合条件的本地分支，保留远端。还会清理闲置超过 24 小时的可核实临时副本和开发缓存、超过 7 天的临时浏览器环境。请先保护仍有用途的目录。AI 不参与自动决定。",
                    windows_sys::w!("开启 Workspace 自动删除？"),
                )
            {
                return Err("已取消".into());
            }
            cfg.recycle = true;
        }
        _ => return Err("不支持的操作".into()),
    }
    if cfg != original {
        if !visible() {
            return Err("设置已变化，请刷新".into());
        }
        let mut j = d.job.lock().unwrap();
        if j.patrol.config != original || j.quitting {
            return Err("设置已变化，请刷新".into());
        }
        plan::persist(&d.dir, Some(&cfg)).map_err(|_| "保存失败")?;
        j.patrol.config = cfg.clone();
        j.sequence += 1;
    }
    let mut out = json!({"enabled":cfg.recycle});
    if action == "read" {
        let v = review::panel(&d.dir).map_err(|e| e.to_string())?;
        let eligible = v["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| selectable(r, false) && r["manualOnly"] != true)
            .collect::<Vec<_>>();
        out["tokens"] = json!(eligible.iter().map(|r| &r["token"]).collect::<Vec<_>>());
        out["bytes"] = json!(eligible.iter().map(|r| row_bytes(r)).sum::<u64>());
    }
    Ok(out)
}

fn pending_count(panel: &Value) -> Result<usize, String> {
    let tokens = panel["items"].as_array().ok_or("缺少工作区记录")?.iter()
        .filter(|item| item["pending"] == true)
        .map(|item| item["token"].as_str().filter(|s| !s.is_empty()).ok_or("缺少工作区标识"))
        .collect::<Result<std::collections::HashSet<_>, _>>()?;
    Ok(tokens.len())
}

#[test]
fn pending_summary_excludes_eligible_items_and_deduplicates_tokens() {
    let panel = json!({"items":[{"token":"a","pending":true},{"token":"a","pending":true},
        {"token":"b","eligible":true},{"token":"c","pending":true}]});
    assert_eq!(pending_count(&panel).unwrap(), 2);
    assert_eq!(pending_count(&json!({"items":[]})).unwrap(), 0);
    assert!(pending_count(&json!({"items":[{"pending":true}]})).is_err());
}

#[tauri::command]
pub async fn worktree_manager(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    action: String,
    values: Vec<String>,
    model: Option<String>,
) -> Result<Value, String> {
    let d = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let visible = || product_enabled() && window.is_visible().unwrap_or(false);
        if !visible() {
            return Err("窗口不可用".into());
        }
        if action == "summary" && window.label() == "main" {
            let panel = review::panel(&d.dir).map_err(|_| "工作区尚未核对")?;
            return Ok(json!({"pending": pending_count(&panel)?}));
        }
        if matches!(action.as_str(),"window"|"overview") && window.label() == "main" {
            let pending = action == "window" && values.first().is_some_and(|s| s == "pending");
            let app = window.app_handle();
            let overview = action == "overview";
            if let Some(w) = app.get_webview_window("worktrees") {
                w.show()
                    .and_then(|_| w.unminimize())
                    .and_then(|_| w.set_focus())
                    .map_err(|_| "无法显示窗口")?;
                w.eval(if overview {
                    "window.dispatchEvent(new Event('wumode-overview'))"
                } else if pending {
                    "window.dispatchEvent(new Event('wumode-pending'))"
                } else {
                    "window.dispatchEvent(new Event('wumode-manage'))"
                }).map_err(|_| "无法切换工作区")?;
            } else {
                tauri::WebviewWindowBuilder::new(
                    app,
                    "worktrees",
                    tauri::WebviewUrl::App(if overview { "index.html?overview" } else if pending { "index.html?tab=pending" } else { "index.html" }.into()),
                )
                .title("Workspace · WuMode")
                .inner_size(960., 700.)
                .min_inner_size(720., 500.)
                .build()
                .map_err(|_| "无法创建窗口")?;
            }
            return Ok(Value::Null);
        }
        if window.label()=="main" && action=="clean" && d.job.lock().unwrap().patrol.config.recycle {
            return batch(&d,&window,&values,false)
        }
        if window.label() != "worktrees" {
            return Err("请打开管理窗口".into());
        }
        let state = &d.dir;
        let first = || values.first().ok_or("请选择目录");
        let err = |e: Box<dyn std::error::Error + Send + Sync>| e.to_string();
        let mut notes = vec![];
        let mut outcome=Value::Null;
        match action.as_str() {
            "appdata_scan" | "appdata_clean" | "appdata_budget" => {
                let _lock = d.candidates.try_lock().map_err(|_| "巡检正在运行，完成后再试")?;
                let live = || workspace_live(&d, &visible);
                if !live() {
                    return Err("巡检暂停或本机任务正在运行".into());
                }
                if action == "appdata_budget" {
                    review::workspace::appdata::configure_tool(state,&values).map_err(err)?;
                    APPDATA_PREVIEW.lock().unwrap().clear();
                    return Ok(Value::Null);
                }
                if action == "appdata_scan" {
                    let result = review::workspace::appdata::scan(state, &live).map_err(err)?;
                    *APPDATA_PREVIEW.lock().unwrap() = result["rows"].as_array().cloned().unwrap_or_default();
                    return Ok(result);
                }
                let message = appdata_message(&APPDATA_PREVIEW.lock().unwrap(), &values)?;
                if !cleanup::confirm_action(&window, &message, windows_sys::w!("确认整理 AppData？")) {
                    return Ok(Value::Null);
                }
                APPDATA_PREVIEW.lock().unwrap().clear();
                return review::workspace::appdata::clean(state, &values, &live).map_err(err);
            }
            "project_processes"=>{
                let app=window.app_handle();
                super::show(app);
                app.get_webview_window("main").ok_or("请稍后打开本机进程")?
                    .eval("window.dispatchEvent(new Event('wumode-project-processes'))").map_err(|_|"无法打开本机进程")?;
                return Ok(Value::Null)
            }
            "sample_project"=>{
                let mut roots=vec![];
                let mut pins=vec![];
                for choice in saved::list(state).map_err(err)? {
                    let mut path=PathBuf::new();
                    if let Ok(pin)=saved::authorize(state,choice.id,false,|root|{path=root.into();true}){
                        if let Ok(dir)=path.canonicalize(){roots.push(dir);pins.push(pin);}
                    }
                }
                return projects::sample(state,first()?,&roots,visible).map_err(err);
            }
            "project_settings"|"project_revoke"=>{
                let limits=if action=="project_settings"{
                    Some(serde_json::from_str::<projects::policy::Settings>(values.get(1).ok_or("缺少策略")?).map_err(|_|"项目策略无效")?)
                }else{None};
                projects::policy::configure(state,first()?,limits,|message|{
                    visible() && cleanup::confirm_action(&window,message,windows_sys::w!("授权完工回收？")) && visible()
                }).map_err(err)?;
            }
            "budget" | "budget_remove"=>{
                let limits=if action=="budget" {
                    Some(serde_json::from_str::<review::workspace::budget::Limits>(values.get(1).ok_or("缺少预算设置")?).map_err(|_|"预算设置无效")?)
                }else{None};
                review::workspace::budget::configure(state,first()?,limits,|message|{
                    visible() && cleanup::confirm_action(&window,message,windows_sys::w!("授权按预算清理缓存？")) && visible()
                }).map_err(err)?;
            }
            "confirm_preview" => {
                let target = values.first().ok_or("缺少确认动作")?.as_str();
                if target == "remove" || target == "outputs" {
                    return single_confirm_preview(
                        &d,
                        &visible,
                        target,
                        values.get(1).ok_or("请选择目录")?,
                    );
                }
                if target == "discard" || target == "clean" {
                    let tokens = if values.len() > 1 {
                        values[1..].to_vec()
                    } else {
                        vec![]
                    };
                    return batch_confirm_preview(&d, &tokens, target == "discard");
                }
                return Err("未知确认操作".into());
            }
            "confirm_cancel" => return Ok(json!(cancel_confirm(first()?))),
            "confirm_commit" => {
                let id = first()?.clone();
                let intent = take_confirm(&id)?;
                let (result, fresh_notes) = commit_confirmed(&d, &visible, intent)?;
                outcome = result;
                notes = fresh_notes;
            }
            "progress" => return Ok(PROGRESS.lock().unwrap().clone().unwrap_or_else(||{let j=d.job.lock().unwrap();json!({"enabled":j.patrol.config.recycle,"paused":j.paused,"next":NEXT.load(std::sync::atomic::Ordering::Relaxed)})})),
            "clean"|"discard"=>{
                outcome=batch(&d,&window,&values,action=="discard")?;
                if outcome.is_null(){return Ok(Value::Null)}
            }
            "read" => {}
            "scan" => {
                let _lock = d
                    .candidates
                    .try_lock()
                    .map_err(|_| "巡检正在运行，请稍后刷新")?;
                let cfg = d.job.lock().unwrap().patrol.config.clone();
                if d.job.lock().unwrap().paused || !d.local_task.idle() {
                    return Err("巡检暂停或本机任务占用，请稍后重试".into());
                }
                notes = inspect(&d, &cfg, false);
                if notes.iter().any(|l| l.starts_with("未完成")) {
                    return Err("扫描中断，请恢复巡检后重试".into());
                }
                patrol::log(state, Some(&notes)).map_err(err)?;
            }
            "pick" => {
                return Ok(json!(
                    rfd::FileDialog::new().set_parent(&window)
                        .set_title("选择要保护的文件夹")
                        .pick_folder()
                ));
            }
            "protect" => review::protect(state, &values).map_err(err)?,
            "release" => review::release(state, first()?).map_err(err)?,
            "hold" => review::hold(state, &values).map_err(err)?,
            "remove" | "outputs" => {
                let _lock = d
                    .candidates
                    .try_lock()
                    .map_err(|_| "巡检正在运行，请稍后再试")?;
                let row = review::open_item(state, first()?).map_err(err)?;
                let dir = Path::new(row["path"].as_str().ok_or("路径不可用")?)
                    .canonicalize()
                    .map_err(|_| "目录不可用")?;
                // A saved root can be this very checkout. Grant pins disallow DELETE,
                // so verify the saved identity without keeping our own handle open.
                let authorized = || {
                    saved::list(state).is_ok_and(|choices| {
                        choices.into_iter().any(|choice| {
                            saved::authorize(state, choice.id, false, |root| {
                                Path::new(root)
                                    .canonicalize()
                                    .is_ok_and(|r| dir.starts_with(r))
                            })
                            .is_ok()
                        })
                    })
                };
                if !authorized() {
                    return Err("请核对常用目录授权".into());
                }
                let only = action == "outputs";
                let copy = row["kind"].is_string();
                let mut revoked = false;
                let done = patrol::cleanup_task(true,||review::manual(
                    state,
                    first()?,
                    only,
                    || visible() && d.local_task.idle() && !d.job.lock().unwrap().paused,
                    |preview| {
                        let result = rfd::MessageDialog::new().set_parent(&window)
                            .set_title(if only {
                                "仅清理构建产物"
                            } else {
                                if copy {
                                    "删除整个临时副本？"
                                } else {
                                    "删除整个工作树？"
                                }
                            })
                            .set_description(preview)
                            .set_buttons(rfd::MessageButtons::OkCancelCustom(
                                if only {
                                    "清理产物".into()
                                } else {
                                    if copy {
                                        "永久删除副本".into()
                                    } else {
                                        "永久删除工作树".into()
                                    }
                                },
                                "取消".into(),
                            ))
                            .show();
                        let confirmed = result == rfd::MessageDialogResult::Ok
                            || result
                                == rfd::MessageDialogResult::Custom(if only {
                                    "清理产物".into()
                                } else {
                                    if copy {
                                        "永久删除副本".into()
                                    } else {
                                        "永久删除工作树".into()
                                    }
                                });
                        revoked = confirmed && !authorized();
                        confirmed && !revoked
                    },
                ))
                .map_err(err)?;
                if revoked {
                    return Err("常用目录授权已变化，未删除".into());
                }
                if !done {
                    return Ok(Value::Null);
                }
                if only {
                    let cfg = d.job.lock().unwrap().patrol.config.clone();
                    notes = inspect(&d, &cfg, false);
                }
            }
            "open" => {
                let row = review::open_item(state, first()?).map_err(err)?;
                let path = Path::new(row["path"].as_str().ok_or("目录失效")?)
                    .canonicalize()
                    .map_err(|_| "目录已移动")?;
                vault::open_directory(Path::new(&label(&path))).map_err(err)?;
                return Ok(Value::Null);
            }
            "models" => {
                return wumode_core::model_settings::workspace::choices(state)
                    .map(|v| json!(v))
                    .map_err(err);
            }
            "ask" => {
                if model.as_deref().is_none_or(str::is_empty){return Err("请先选择分析模型".into())}
                let _one = d.model_query.try_lock().map_err(|_| "模型正在使用中")?;
                return review::explain_with_model(state, &values, model, visible, |preview| {
                    rfd::MessageDialog::new().set_parent(&window)
                        .set_title("这是什么？ · 确认发送给所选 AI")
                        .set_description(preview)
                        .set_buttons(rfd::MessageButtons::OkCancel)
                        .show()
                        == rfd::MessageDialogResult::Ok
                });
            }
            _ => return Err("未知操作".into()),
        }
        let mut panel = review::panel(state).map_err(err)?;
        panel["projects"]=json!(projects::list(state).map_err(err)?);
        panel["budgets"]=json!(review::workspace::budget::summary(state,&panel).map_err(err)?);
        panel["scheduled"]=json!(!d.job.lock().unwrap().patrol.config.roots.is_empty());
        panel["folders"] = json!(
            saved::list(state)
                .map_err(|_| "无法读取常用目录")?
                .into_iter()
                .filter_map(|c| c.label)
                .collect::<Vec<_>>()
        );
        panel["enabled"] = json!(d.job.lock().unwrap().patrol.config.recycle);
        panel["history"] = json!(patrol::activity(state).map_err(err)?);
        panel["outcome"]=outcome;
        panel["paused"]=json!(d.job.lock().unwrap().paused);
        panel["next"]=json!(NEXT.load(std::sync::atomic::Ordering::Relaxed));
        panel["notes"] = json!(if notes.is_empty() {
            patrol::log(state, None).map_err(err)?
        } else {
            notes
        });
        Ok(panel)
    })
    .await
    .map_err(|_| "管理窗口操作中断")?
}

#[test]
fn confirmation_intents_are_scoped_single_use_and_expire() {
    let first = remember_confirm("remove", &["one".into()], "preview one");
    assert!(!cancel_confirm("other"));
    let taken = take_confirm(&first).expect("current intent");
    assert_eq!(taken.action, "remove");
    assert_eq!(taken.tokens, vec!["one"]);
    assert_eq!(taken.expected, "preview one");
    assert!(take_confirm(&first).unwrap_err().contains("失效"));

    let second = remember_confirm("discard", &["two".into()], "preview two");
    assert!(take_confirm(&first).is_err());
    let second_taken = take_confirm(&second).expect("mismatched id must not consume");
    assert_eq!(second_taken.action, "discard");

    let stale = remember_confirm("clean", &["three".into()], "preview three");
    CONFIRM.lock().unwrap().as_mut().unwrap().created =
        Instant::now() - CONFIRM_TTL - Duration::from_secs(1);
    assert!(take_confirm(&stale).unwrap_err().contains("过期"));
    assert!(CONFIRM.lock().unwrap().is_none());

    let cancelled = remember_confirm("clean", &[], "preview four");
    assert!(cancel_confirm(&cancelled));
    assert!(!cancel_confirm(&cancelled));
    assert!(take_confirm(&cancelled).is_err());
}

#[test]
fn appdata_confirmation_is_bound_to_the_selected_paths() {
    let rows = [json!({"token":"a","path":"first","estimate":1024}),
                json!({"token":"b","path":"second","estimate":1024})];
    let message = appdata_message(&rows, &["a".into()]).unwrap();
    assert!(message.contains("first") && !message.contains("second"));
    assert!(appdata_message(&rows, &["a".into(), "a".into()]).is_err());
    assert!(appdata_message(&rows, &["missing".into()]).is_err());
}

#[test]
fn artifact_confirmation_lists_only_the_manifest_and_retention() {
    let row = json!({"artifact":true,"releaseFiles":["Demo-1.0.9-x64.msi"],"reason":"保留最新及回退",
        "kind":"历史安装包与发布产物","facts":{"selectedFiles":1,"estimate":4096}});
    let item = confirm_item(&row);
    assert_eq!(item["outputs"], row["releaseFiles"]);
    assert_eq!(item["retention"], row["reason"]);
    assert_eq!(item["files"], 1);
    assert!(selection_message(&[row], false).unwrap().contains("历史产物 1 组"));
}

#[test]
fn confirmation_preview_uses_the_same_display_size_as_the_queue() {
    let cache = json!({"path":"D:/cache","cache":true,"facts":{"files":7,"selectedFiles":3,"bytes":4096,"estimate":1024}});
    let item = confirm_item(&cache);
    assert_eq!(item["bytes"], 1024);
    assert_eq!(item["files"], 3);
    assert_eq!(item["estimate"], 1024);
    let rows = [json!({
        "path": "D:/x",
        "branch": "topic",
        "target": "main",
        "size": {"bytes": 2048},
        "facts": {"bytes": 4096, "files": 2, "local": 1, "localBytes": 10}
    })];
    let preview = confirmation_json(
        "id".into(),
        "remove",
        "永久删除这个工作树？".into(),
        "永久删除工作树",
        "message",
        &rows,
        "lose",
        &["keep"],
        "无法撤销",
        "warning",
    );
    assert_eq!(preview["totalBytes"], 2048);
    assert_eq!(preview["items"][0]["bytes"], 2048);
    assert_eq!(preview["items"][0]["local"], 1);
    assert_eq!(preview["expiresInSeconds"], CONFIRM_TTL.as_secs());
}

#[test]
fn desktop_patrol_reopens_without_duplicate_removal() -> wumode_core::Result<()> {
    checkout_case(false, false, None)
}
#[test]
fn selected_git_with_automation_off() -> wumode_core::Result<()> {
    checkout_case(true, false, None)
}
#[test]
fn pending_git_needs_a_separate_batch_and_keeps_branch() -> wumode_core::Result<()> {
    checkout_case(true, true, None)
}
#[test]
fn pending_git_is_removed_only_after_a_confirmed_intent() -> wumode_core::Result<()> {
    checkout_case(true, true, Some("remove"))
}
#[test]
fn pending_batch_is_removed_only_after_a_confirmed_intent() -> wumode_core::Result<()> {
    checkout_case(true, true, Some("discard"))
}
#[cfg(test)]
fn checkout_case(
    selected: bool,
    pending: bool,
    confirmed: Option<&str>,
) -> wumode_core::Result<()> {
    use std::{
        fs,
        os::windows::{fs::OpenOptionsExt, process::CommandExt},
        time::{Duration, SystemTime},
    };
    fn age(p: &Path) -> std::io::Result<()> {
        if p.is_dir() {
            for f in fs::read_dir(p)? {
                age(&f?.path())?
            }
        }
        fs::File::options()
            .access_mode(0x100)
            .custom_flags(0x02000000)
            .open(p)?
            .set_modified(SystemTime::now() - Duration::from_secs(1200))
    }
    let tmp = tempfile::tempdir()?;
    let scope = tmp.path().join("projects");
    let state = tmp.path().join("data");
    fs::create_dir(&scope)?;
    fs::create_dir(&state)?;
    let repo = scope.join("repo");
    let tree = scope.join("task");
    let git = |dir: &Path, args: &[&str]| {
        let r = std::process::Command::new("git")
            .creation_flags(0x08000000)
            .current_dir(dir)
            .env("GIT_COMMITTER_DATE", "1700000000 +0000")
            .env("GIT_AUTHOR_DATE", "1700000000 +0000")
            .env("GIT_CONFIG_GLOBAL", "NUL")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .args([
                "-c",
                "user.name=test",
                "-c",
                "user.email=test@example.invalid",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(
            r.status.success(),
            "{args:?} {} {:?}",
            r.status,
            String::from_utf8_lossy(&r.stderr)
        );
    };
    git(&scope, &["init", "-b", "main", "repo"]);
    git(&repo, &["commit", "--allow-empty", "-m", "base"]);
    git(&repo, &["worktree", "add", "-b", "topic", "../task"]);
    fs::write(tree.join("test.txt"), "fixture")?;
    git(&tree, &["add", "."]);
    git(&tree, &["commit", "-m", "test"]);
    git(&repo, &["merge", "--ff-only", "topic"]);
    if pending {
        fs::write(tree.join("local.py"), "local")?;
    }
    age(&tree)?;
    age(&repo.join(".git/worktrees"))?;
    let id = saved::remember(&state, &scope)?;
    let mut cfg = Config {
        roots: vec![plan::Rule { id, threshold: 30 }],
        alerts: true,
        persistent: true,
        limit: 20,
        delta: 50,
        ..Default::default()
    };
    let open = || -> wumode_core::Result<Arc<Desktop>> {
        let d = Arc::new(Desktop::local(state.clone()));
        d.job.lock().unwrap().patrol.config = plan::restore(&state)?.unwrap();
        Ok(d)
    };
    let mut notice = None;
    plan::persist(&state, Some(&cfg))?;
    if selected {
        git(&repo, &["config", "gitflow.branch.develop", "main"]);
        let d = open()?;
        inspect(&d, &cfg, false);
        let v = review::panel(&state)?;
        let row = &v["items"][0];
        assert_eq!(
            row[if pending { "pending" } else { "eligible" }],
            true,
            "{row}"
        );
        let tokens = [row["token"].as_str().unwrap().to_string()];
        assert!(selected_rows(&v, &tokens, !pending).is_err());
        let rows = selected_rows(&v, &tokens, pending)?;
        let res = if let Some(kind) = confirmed {
            let preview = match kind {
                "remove" => single_confirm_preview(&d, &|| true, "remove", &tokens[0]).unwrap(),
                "discard" => batch_confirm_preview(&d, &tokens, true).unwrap(),
                other => panic!("unsupported confirmed fixture mode: {other}"),
            };
            assert!(tree.exists(), "preview must not remove anything");
            assert_eq!(preview["action"], kind);
            assert_eq!(preview["count"], 1);
            assert_eq!(preview["items"][0]["path"], rows[0]["path"]);
            let id = preview["id"].as_str().unwrap().to_owned();
            let intent = take_confirm(&id).expect("fresh intent");
            assert_eq!(intent.action, kind);
            assert!(take_confirm(&id).is_err(), "intent is single-use");
            let (result, _) = commit_confirmed(&d, &|| true, intent).unwrap();
            assert!(
                take_confirm(&id).is_err(),
                "committed intent cannot be replayed"
            );
            if kind == "remove" {
                assert!(
                    result.is_null(),
                    "single removal reports through the panel, not an outcome"
                );
                json!({"removed": 1})
            } else {
                result
            }
        } else {
            patrol::cleanup_task(true, || run_selection(&d, &rows, pending, &|| true))?
        };
        git(&repo, &["rev-parse", "--verify", "refs/heads/topic"]);
        let audit = &patrol::history(&state)?[0];
        assert_eq!(audit["branchDeleted"], false);
        assert_eq!(audit["registeredBefore"], true);
        assert_eq!(audit["registeredAfter"], false);
        assert_eq!(audit["pathAfter"], false);
        assert!(audit["freeBefore"].is_number() && audit["freeAfter"].is_number());
        assert_eq!(res["removed"], 1, "{res}");
        assert!(!tree.exists() && repo.join("test.txt").is_file());
        assert_eq!(patrol::history(&state)?[0]["manual"], true);
        return Ok(());
    }
    assert!(schedule(&open()?, &mut notice));
    assert!(tree.exists());
    cfg.recycle = true;
    plan::persist(&state, Some(&cfg))?;
    let d = open()?;
    d.job.lock().unwrap().paused = true;
    schedule(&d, &mut notice);
    assert!(tree.exists());
    d.job.lock().unwrap().paused = false;
    git(
        &repo,
        &["remote", "add", "origin", "https://example.invalid/repo"],
    );
    schedule(&d, &mut notice);
    assert!(tree.exists());
    git(&repo, &["remote", "remove", "origin"]);
    git(&repo, &["config", "gitflow.branch.develop", "main"]);
    assert!(schedule(&d, &mut notice));
    assert!(!tree.exists(), "{:?}", patrol::log(&state, None)?);
    assert!(notice.unwrap().contains("回收 1"));
    drop(d);
    assert!(schedule(&open()?, &mut None));
    assert_eq!(patrol::history(&state)?.len(), 1);
    assert!(repo.join("test.txt").is_file());
    Ok(())
}

#[test]
fn workspace_preview_manual_scan_and_two_patrols() -> wumode_core::Result<()> {
    use std::{
        fs,
        os::windows::fs::OpenOptionsExt,
        time::{Duration, SystemTime},
    };
    let tmp = tempfile::tempdir()?;
    let state = tmp.path().join("data");
    let repo = tmp.path().join("repo");
    fs::create_dir(&state)?;
    fs::create_dir(&repo)?;
    assert!(
        std::process::Command::new("git")
            .current_dir(&repo)
            .args(["init", "-b", "main"])
            .output()?
            .status
            .success()
    );
    let cache = repo.join(".pytest_cache");
    fs::create_dir(&cache)?;
    let file = cache.join("CACHEDIR.TAG");
    fs::write(&file, [0u8; 4096])?;
    for p in [&file, &cache] {
        fs::File::options()
            .access_mode(0x100)
            .custom_flags(0x02000000)
            .open(p)?
            .set_modified(SystemTime::now() - Duration::from_secs(172800))?;
    }
    let id = saved::remember(&state, &repo)?;
    let d = Arc::new(Desktop::local(state.clone()));
    let mut cfg = Config {
        roots: vec![plan::Rule { id, threshold: 30 }],
        alerts: true,
        persistent: true,
        limit: 20,
        delta: 50,
        ..Default::default()
    };
    d.job.lock().unwrap().patrol.config = cfg.clone();
    let check = |label: &str, expected| -> wumode_core::Result<()> {
        let v = review::panel(&state)?;
        let bytes = v["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| r["eligible"] == true)
            .map(|r| r["facts"]["bytes"].as_u64().unwrap())
            .sum::<u64>();
        let result = (
            bytes,
            v["summary"]["removed"].as_u64().unwrap(),
            patrol::history(&state)?.len(),
            cache.exists(),
        );
        println!("{label} {result:?}");
        assert_eq!(result, expected);
        Ok(())
    };
    assert!(schedule(&d, &mut None));
    check("preview", (4096, 0, 0, true))?;
    cfg.recycle = true;
    d.job.lock().unwrap().patrol.config = cfg.clone();
    check("enabled", (4096, 0, 0, true))?;
    inspect(&d, &cfg, false);
    check("manual", (4096, 0, 0, true))?;
    assert!(schedule(&d, &mut None));
    check("automatic", (0, 1, 1, false))?;
    assert!(schedule(&d, &mut None));
    check("next", (0, 0, 1, false))?;
    Ok(())
}

#[test]
fn manual_cleanup_revalidates_and_never_widens_selection() -> wumode_core::Result<()> {
    use std::{
        fs,
        os::windows::fs::OpenOptionsExt,
        time::{Duration, SystemTime},
    };
    let tmp = tempfile::tempdir()?;
    let state = tmp.path().join("data");
    let repo = tmp.path().join("repo");
    fs::create_dir(&state)?;
    fs::create_dir(&repo)?;
    assert!(
        std::process::Command::new("git")
            .current_dir(&repo)
            .args(["init", "-b", "main"])
            .output()?
            .status
            .success()
    );
    for n in ["good", "changed", "unselected", "protected"] {
        let dir = repo.join(n).join(".pytest_cache");
        fs::create_dir_all(&dir)?;
        let file = dir.join("CACHEDIR.TAG");
        fs::write(&file, b"test")?;
        for p in [&file, &dir] {
            fs::File::options()
                .access_mode(0x100)
                .custom_flags(0x02000000)
                .open(p)?
                .set_modified(SystemTime::now() - Duration::from_secs(172800))?;
        }
    }
    saved::remember(&state, &repo)?;
    let d = Arc::new(Desktop::local(state.clone()));
    review::workspace::scan(&state, &[repo.clone()], false, || true)?;
    let panel = review::panel(&state)?;
    let tokens = panel["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|v| !v["path"].as_str().unwrap().contains("unselected"))
        .map(|v| v["token"].as_str().unwrap().to_string())
        .collect::<Vec<_>>();
    assert_eq!(tokens.len(), 3);
    assert!(selected_rows(&panel, &tokens, true).is_err());
    assert!(selected_rows(&panel, &[tokens[0].clone(), tokens[0].clone()], false).is_err());
    let rows = selected_rows(&panel, &tokens, false)?;
    fs::write(repo.join("changed/.pytest_cache/new.py"), b"keep")?;
    review::protect(&state, &[label(&repo.join("protected"))])?;
    let result = patrol::cleanup_task(true, || run_selection(&d, &rows, false, &|| true))?;
    assert_eq!(result["removed"], 1, "{result}");
    assert_eq!(result["skips"].as_array().unwrap().len(), 2);
    assert!(!repo.join("good/.pytest_cache").exists());
    for n in ["changed", "unselected", "protected"] {
        assert!(repo.join(n).join(".pytest_cache/CACHEDIR.TAG").exists())
    }
    let history = patrol::activity(&state)?;
    assert_eq!(history.len(), 3);
    assert!(
        history.iter().all(|v| v["task"].is_string()
            && v["task"] == history[0]["task"]
            && v["manual"] == true)
    );
    assert_eq!(patrol::history(&state)?.len(), 1);
    Ok(())
}

#[test]
fn batch_refuses_overlaps_stale_registrations_and_local_edits() {
    let panel = json!({"items":[
        {"path":"D:/project","token":"parent","eligible":true},
        {"path":"d:/PROJECT/cache","token":"child","eligible":true},
        {"path":"D:/gone","token":"stale","registration":true,"eligible":true},
        {"path":"D:/changed","token":"dirty","pending":true,"modified":1,"facts":{"local":0}},
        {"path":"D:/untracked","token":"new","pending":true,"modified":1,"facts":{"local":1}},
        {"path":"D:/unmerged","token":"branch","pending":true,"reason":"尚未合入","facts":{}}
    ]});
    assert!(selected_rows(&panel, &["parent".into(), "child".into()], false).is_err());
    assert!(selected_rows(&panel, &["stale".into()], false).is_err());
    assert!(selected_rows(&panel, &["dirty".into(), "new".into()], true).is_err());
    assert!(selected_rows(&panel, &["branch".into()], true).is_err());
    assert_eq!(
        selected_rows(&panel, &["child".into()], false)
            .unwrap()
            .len(),
        1
    );
}
