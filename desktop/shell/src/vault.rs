use super::*;
use std::sync::atomic::{AtomicBool, Ordering};
use witchup_core::transfer::{CopyPreview, CopyRoots};

fn visible(window: &tauri::WebviewWindow) -> bool {
    crate::product_enabled() && window.label() == "main" && window.is_visible().unwrap_or(false)
}

pub(super) fn reveal(path: &std::path::Path) -> witchup_core::Result<()> {
    use std::{ffi::c_void, os::windows::ffi::OsStrExt};
    #[link(name = "shell32")]
    unsafe extern "system" {
        fn ILCreateFromPathW(path: *const u16) -> *mut c_void;
        fn ILFree(item: *mut c_void);
        fn SHOpenFolderAndSelectItems(
            item: *const c_void,
            count: u32,
            children: *const *const c_void,
            flags: u32,
        ) -> i32;
    }
    #[link(name = "ole32")]
    unsafe extern "system" {
        fn CoInitializeEx(reserved: *mut c_void, flags: u32) -> i32;
        fn CoUninitialize();
    }
    let raw = path
        .to_str()
        .and_then(|s| s.strip_prefix(r"\\?\"))
        .ok_or("local path")?;
    let wide: Vec<_> = std::ffi::OsStr::new(raw).encode_wide().chain([0]).collect();
    if wide.len() > 260 {
        return Err("shell path too long".into());
    }
    // Absolute PIDL with zero children selects the file in its parent. No shell command.
    unsafe {
        if CoInitializeEx(std::ptr::null_mut(), 2) < 0 {
            return Err("COM unavailable".into());
        }
        let item = ILCreateFromPathW(wide.as_ptr());
        let ok = if item.is_null() {
            false
        } else {
            let status = SHOpenFolderAndSelectItems(item, 0, std::ptr::null(), 0);
            ILFree(item);
            status == 0
        };
        CoUninitialize();
        if !ok {
            return Err("shell unavailable".into());
        }
    }
    Ok(())
}
#[tauri::command]
pub async fn locate(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    id: i64,
    entry: i64,
    exclude_private: Option<bool>,
) -> Result<bool, String> {
    if !visible(&window) {
        return Err("窗口不可用".into());
    }
    let Some(root) = rfd::AsyncFileDialog::new()
        .set_title("选择原扫描根目录以核对并定位文件")
        .pick_folder()
        .await
    else {
        return Ok(false);
    };
    let Some(private) = private_roots(root.path(), exclude_private.unwrap_or(false)).await else {
        return Ok(false);
    };
    let d = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        Grant::inventory(root.path(), &d.dir, &private, false)
            .and_then(|g| {
                g.locate(&d.dir, id, entry, |path| {
                    if !visible(&window) || d.job.lock().unwrap().quitting {
                        return Err("closed".into());
                    }
                    reveal(path)
                })
            })
            .map(|_| true)
            .map_err(|_| "根目录不匹配、文件已变化或无法定位，请重新扫描。".to_owned())
    })
    .await
    .map_err(|_| "定位中断")?
}

#[derive(Clone, Serialize, Default)]
pub struct CopyState {
    phase: &'static str,
    files: usize,
    bytes: u64,
    verified: usize,
    copied: usize,
    rechecked: usize,
}
struct Active(Arc<Desktop>);
impl Active {
    fn update(&self, f: impl FnOnce(&mut CopyState)) {
        let mut j = self.0.job.lock().unwrap();
        f(&mut j.copy);
        j.sequence += 1;
    }
}
impl Drop for Active {
    fn drop(&mut self) {
        let mut j = self.0.job.lock().unwrap();
        let cancelled = j
            .copy_stop
            .take()
            .is_some_and(|s| s.load(Ordering::Acquire));
        if !matches!(
            j.copy.phase,
            "backup_checked"
                | "backup_cancelled"
                | "backup_failed"
                | "verified"
                | "cache_target"
                | "cache_source"
                | "cancelled"
        ) {
            j.copy.phase = if cancelled { "cancelled" } else { "failed" };
        }
        j.sequence += 1;
    }
}
#[tauri::command]
pub fn cancel_copy(state: State<Arc<Desktop>>) {
    if let Some(stop) = &state.job.lock().unwrap().copy_stop {
        stop.store(true, Ordering::Release)
    }
}
#[tauri::command]
pub async fn stage_copy(
    checkout: Option<bool>,
    cache: Option<bool>,
    shared: Option<bool>,
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
) -> Result<(), String> {
    if !visible(&window) {
        return Err("窗口不可用".into());
    }
    if (shared == Some(true) && cache != Some(true))
        || (cache == Some(true) && checkout == Some(true))
    {
        return Err("模式冲突".into());
    }
    let (active, stop) = begin_copy(&state, "selecting")?;
    let pick = |title: &str| rfd::AsyncFileDialog::new().set_title(title).pick_folder();
    let linked = checkout == Some(true);
    let Some(source) = pick(if linked {
        "选择已完工且允许核对内容的源附加工作树"
    } else {
        "选择允许读取和核对内容的源目录"
    })
    .await
    else {
        active.update(|s| s.phase = "cancelled");
        return Ok(());
    };
    if stop.load(Ordering::Acquire) || !visible(&window) {
        return Ok(());
    }
    let Some(target) = pick(if linked {
        "选择另一卷同提交的空附加工作树或原暂存树"
    } else {
        "选择另一卷的空目录或原暂存目录"
    })
    .await
    else {
        active.update(|s| s.phase = "cancelled");
        return Ok(());
    };
    let mut dependencies = Vec::new();
    if shared == Some(true) {
        loop {
            if !visible(&window) || stop.load(Ordering::Acquire) {
                return Ok(());
            }
            let Some(dep) = pick("仅选择允许核对硬链接的 .venv 或 node_modules 目录").await
            else {
                active.update(|s| s.phase = "cancelled");
                return Ok(());
            };
            dependencies.push(dep.path().to_owned());
            if dependencies.len() == 16 {
                break;
            }
            if !visible(&window) || stop.load(Ordering::Acquire) {
                return Ok(());
            }
            let message = format!(
                "已选 {} 个依赖目录。是否继续选择另一个项目的依赖目录？选择“否”开始核对，选择“取消”退出。",
                dependencies.len()
            );
            let answer = rfd::AsyncMessageDialog::new()
                .set_title("核对共享缓存")
                .set_description(message)
                .set_buttons(rfd::MessageButtons::YesNoCancel)
                .show()
                .await;
            match answer {
                rfd::MessageDialogResult::Yes => continue,
                rfd::MessageDialogResult::No => break,
                _ => {
                    active.update(|s| s.phase = "cancelled");
                    return Ok(());
                }
            }
        }
    }
    let main = if linked {
        let Some(main) = pick("选择这两棵工作树所属的主仓库").await else {
            active.update(|s| s.phase = "cancelled");
            return Ok(());
        };
        let prompt = format!(
            "确认两棵工作树均已停止使用，允许核对 Git 登记、分支、索引和文件内容？\n源 {}\n目标 {}\n主仓库 {}\n仅生成预览，不改动 Git 登记。",
            source.path().display(),
            target.path().display(),
            main.path().display()
        );
        if !visible(&window)
            || stop.load(Ordering::Acquire)
            || rfd::AsyncMessageDialog::new()
                .set_title("核对完工工作树")
                .set_description(prompt)
                .set_buttons(rfd::MessageButtons::OkCancel)
                .show()
                .await
                != rfd::MessageDialogResult::Ok
        {
            active.update(|s| s.phase = "cancelled");
            return Ok(());
        }
        Some(main)
    } else {
        None
    };
    tauri::async_runtime::spawn_blocking(move || {
        run_stage(
            active,
            stop,
            source.path(),
            target.path(),
            (
                main.as_ref().map(|m| m.path()),
                cache == Some(true),
                dependencies.as_slice(),
            ),
            || visible(&window),
            |prompt| {
                rfd::MessageDialog::new()
                    .set_title("确认跨卷暂存")
                    .set_description(prompt)
                    .set_buttons(rfd::MessageButtons::OkCancel)
                    .show()
                    == rfd::MessageDialogResult::Ok
            },
        )
    })
    .await
    .map_err(|_| "暂存中断".to_owned())
}
fn run_stage(
    active: Active,
    stop: Arc<AtomicBool>,
    a: &std::path::Path,
    b: &std::path::Path,
    mode: (Option<&std::path::Path>, bool, &[std::path::PathBuf]),
    visible: impl Fn() -> bool,
    confirm: impl FnOnce(String) -> bool,
) {
    let (main, cache, dependencies) = mode;
    let live = || {
        let j = active.0.job.lock().unwrap();
        !j.paused && !j.quitting && !stop.load(Ordering::Acquire)
    };
    if !live() || !visible() {
        return;
    }
    active.update(|s| s.phase = "inspecting");

    let Ok(plan) =
        CopyRoots::select(a, b, std::slice::from_ref(&active.0.dir)).and_then(|r| match main {
            None if cache && !dependencies.is_empty() => {
                CopyPreview::shared_caches(r, dependencies, &active.0.dir, &stop)
            }
            Some(repo) => CopyPreview::checkouts(r, repo, &active.0.dir, &stop),
            None if cache => CopyPreview::cache(r, &stop),
            None => CopyPreview::inspect(r, &stop),
        })
    else {
        return;
    };
    if !live() || !visible() {
        return;
    }
    active.update(|s| {
        s.files = plan.files;
        s.bytes = plan.bytes;
        s.phase = "review"
    });
    let prompt = format!(
        "源目录  {}\n目标目录  {}\n共 {} 个文件，{} 字节。\n复核已有副本，仅补传缺少的文件。保留源目录，不切换路径。",
        a.display(),
        b.display(),
        plan.files,
        plan.bytes
    );
    let rollback = cache
        && match plan.cache_on_target(&active.0.dir) {
            Ok(value) => value,
            Err(_) => return,
        };
    let prompt = if cache {
        let mode = if rollback {
            "仅复核并回退到源目录，不复制文件"
        } else {
            "复制、复核后切换到目标目录"
        };
        let dep = dependencies
            .iter()
            .map(|p| format!("仅核对共享文件身份 {}\n", p.display()))
            .collect::<String>();
        format!(
            "{dep}共享缓存演练 · 请确认已停止所有写入。{mode}。仅修改桌面演练配置，保留两份缓存，不更改工具设置。pnpm 项目链接仅留在源端。\n源 {}\n目标 {}\n{} 个文件，{} 字节",
            a.display(),
            b.display(),
            plan.files,
            plan.bytes
        )
    } else if main.is_some() {
        format!("跨卷工作树副本 · 保留各自的 Git 登记及分支。包括未跟踪和忽略文件。\n{prompt}")
    } else {
        prompt
    };
    if !confirm(prompt) || !live() || !visible() {
        active.update(|s| s.phase = "cancelled");
        return;
    }
    active.update(|s| s.phase = "copying");
    if rollback {
        if plan
            .switch_cache(&active.0.dir, &stop, false, || live() && visible())
            .is_ok()
        {
            active.update(|s| s.phase = "cache_source")
        }
        return;
    }
    let after = |n| active.update(|s| s.verified = n);
    let result = if cache {
        plan.stage_cache(&active.0.dir, &stop, after, || live() && visible())
    } else {
        plan.stage(&active.0.dir, &stop, after)
    };
    if let Ok(receipt) = result {
        active.update(|s| {
            s.phase = if cache { "cache_target" } else { "verified" };
            s.copied = receipt.copied;
            s.rechecked = receipt.rechecked
        })
    }
}

#[cfg(feature = "smoke")]
pub fn rehearsal(d: Arc<Desktop>, source: &std::path::Path, target: &std::path::Path) -> bool {
    let cache_dir = tempfile::tempdir_in(target.parent().unwrap()).unwrap();
    for (allow, expected, copied, rechecked) in [
        (false, "cancelled", 0, 0),
        (true, "verified", 1, 0),
        (true, "verified", 0, 1),
        (true, "cache_target", 1, 0),
        (true, "cache_source", 0, 0),
        (true, "verified", 0, 1),
    ] {
        let stop = Arc::new(AtomicBool::new(false));
        {
            let mut j = d.job.lock().unwrap();
            j.copy_stop = Some(stop.clone());
            j.copy = CopyState::default();
        }
        run_stage(
            Active(d.clone()),
            stop,
            source,
            if expected.starts_with("cache_") {
                cache_dir.path()
            } else {
                target
            },
            (None, expected.starts_with("cache_"), &[]),
            || true,
            |s| allow && s.contains("1 个文件"),
        );
        let j = d.job.lock().unwrap();
        if j.copy_stop.is_some()
            || j.copy.phase != expected
            || j.copy.copied != copied
            || j.copy.rechecked != rechecked
        {
            return false;
        }
    }
    true
}
fn begin_copy(
    state: &State<'_, Arc<Desktop>>,
    phase: &'static str,
) -> Result<(Active, Arc<AtomicBool>), String> {
    let stop = Arc::new(AtomicBool::new(false));
    let active = {
        let mut j = state.job.lock().unwrap();
        if j.paused
            || j.draining()
            || j.quitting
            || j.copy_stop.is_some()
            || j.duplicate.is_some()
            || j.grant.is_some()
            || j.pairing_busy
            || j.delegated()
        {
            return Err("请先结束其他操作或恢复新任务".into());
        }
        j.copy_stop = Some(stop.clone());
        j.copy = CopyState {
            phase,
            ..Default::default()
        };
        j.sequence += 1;
        Active(state.inner().clone())
    };

    Ok((active, stop))
}

#[tauri::command]
pub async fn review_backups(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    internal: bool,
) -> Result<Option<witchup_core::migration::Review>, String> {
    if !visible(&window) {
        return Err("hidden".into());
    }
    let (active, stop) = begin_copy(&state, "backup_checking")?;
    tauri::async_runtime::spawn_blocking(move || review_selected(active, stop, window, internal))
        .await
        .map_err(|_| "interrupted")?
}
fn review_selected(
    active: Active,
    stop: Arc<AtomicBool>,
    window: tauri::WebviewWindow,
    internal: bool,
) -> Result<Option<witchup_core::migration::Review>, String> {
    let live = || visible(&window) && !stop.load(Ordering::Acquire);
    let review = || -> Result<_, String> {
        let _guard = active.0.cleanup.try_lock().map_err(|_| "busy")?;
        if !live() {
            return Ok(None);
        }
        let Some(paths) = rfd::FileDialog::new()
            .set_title("选择已关闭的旧版备份文件")
            .add_filter("备份文件", &["json", "sqlite", "db"])
            .pick_files()
        else {
            return Ok(None);
        };
        if paths.is_empty() || paths.len() > 16 {
            return Err("selection".into());
        }
        let version = if internal { "内部版" } else { "公开版" };
        let names = paths
            .iter()
            .map(|p| p.to_str().ok_or("unsupported"))
            .collect::<Result<Vec<_>, _>>()?
            .join("\n");
        let message = format!(
            "确认以下文件均是独立备份，Assistant 来源为{version}？仅在内存演练恢复及两次重复导入。只显示汇总，不启用旧授权、不执行任务、不改写来源。\n{names}"
        );
        if !live()
            || !super::cleanup::confirm_action(&window, &message, windows_sys::w!("本地迁移核对"))
            || !live()
        {
            return Ok(None);
        }
        let report = witchup_core::migration::review_backups(&paths, internal, live)
            .map_err(|_| "unsupported")?;
        Ok(Some(report))
    };
    let result = if live() { review() } else { Ok(None) };
    let result = if live() { result } else { Ok(None) };
    active.update(|s| {
        s.phase = match result {
            Ok(Some(_)) => "backup_checked",
            Ok(None) => "backup_cancelled",
            Err(_) => "backup_failed",
        }
    });
    result
}

pub(super) fn open_directory(path: &std::path::Path) -> witchup_core::Result<()> {
    use std::os::windows::process::CommandExt;
    let explorer = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .ok_or("Windows unavailable")?
        .join("explorer.exe");
    std::process::Command::new(explorer)
        .arg(path)
        .creation_flags(0x08000000)
        .spawn()?;
    Ok(())
}
#[tauri::command]
pub async fn open_index_folder(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    id: i64,
    path: String,
    folder: bool,
) -> Result<(), String> {
    let d = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        if !visible(&window) {
            return Err("窗口不可用".to_owned());
        }
        witchup_core::discovery::with_folder(&d.dir, id, &path, folder, |p| {
            if !visible(&window) {
                return Err("hidden".into());
            }
            open_directory(p)
        })
        .map_err(|_| "无法打开文件夹，请检查磁盘连接或重新扫描。".to_owned())
    })
    .await
    .map_err(|_| "操作中断".to_owned())?
}
