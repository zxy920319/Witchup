use super::*;

fn visible(window: &tauri::WebviewWindow) -> bool {
    crate::product_enabled() && window.label() == "main" && window.is_visible().unwrap_or(false)
}

pub(super) fn reveal(path: &std::path::Path) -> wumode_core::Result<()> {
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
    let Some(root) = rfd::AsyncFileDialog::new().set_parent(&window)
        .set_title(crate::language::text("选择原扫描根目录以核对并定位文件"))
        .pick_folder()
        .await
    else {
        return Ok(false);
    };
    let Some(private) = private_roots(&window, root.path(), exclude_private.unwrap_or(false)).await else {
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

pub(super) fn open_directory(path: &std::path::Path) -> wumode_core::Result<()> {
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
        wumode_core::discovery::with_folder(&d.dir, id, &path, folder, |p| {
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
