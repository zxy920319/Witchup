use super::*;
use std::sync::atomic::{AtomicBool, Ordering};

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
pub struct BackupReviewState {
    phase: &'static str,
}
struct Active(Arc<Desktop>);
impl Active {
    fn update(&self, f: impl FnOnce(&mut BackupReviewState)) {
        let mut j = self.0.job.lock().unwrap();
        f(&mut j.backup_review);
        j.sequence += 1;
    }
}
impl Drop for Active {
    fn drop(&mut self) {
        let mut j = self.0.job.lock().unwrap();
        let cancelled = j
            .backup_review_stop
            .take()
            .is_some_and(|s| s.load(Ordering::Acquire));
        if !matches!(
            j.backup_review.phase,
            "backup_checked" | "backup_cancelled" | "backup_failed"
        ) {
            j.backup_review.phase = if cancelled {
                "backup_cancelled"
            } else {
                "backup_failed"
            };
        }
        j.sequence += 1;
    }
}
#[tauri::command]
pub fn cancel_backup_review(state: State<Arc<Desktop>>) {
    if let Some(stop) = &state.job.lock().unwrap().backup_review_stop {
        stop.store(true, Ordering::Release)
    }
}
fn begin_backup_review(
    state: &State<'_, Arc<Desktop>>,
) -> Result<(Active, Arc<AtomicBool>), String> {
    let stop = Arc::new(AtomicBool::new(false));
    let active = {
        let mut j = state.job.lock().unwrap();
        if j.paused
            || j.draining()
            || j.quitting
            || j.backup_review_stop.is_some()
            || j.duplicate.is_some()
            || j.grant.is_some()
            || j.pairing_busy
            || j.delegated()
        {
            return Err("请先结束其他操作或恢复新任务".into());
        }
        j.backup_review_stop = Some(stop.clone());
        j.backup_review.phase = "backup_checking";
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
    let (active, stop) = begin_backup_review(&state)?;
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
