use super::*;
use std::ptr::{null, null_mut};
use windows_sys::Win32::{
    Foundation::{ERROR_FILE_NOT_FOUND, ERROR_NO_MORE_ITEMS},
    System::Registry::*,
};

struct Key(HKEY);
impl Drop for Key {
    fn drop(&mut self) {
        unsafe {
            RegCloseKey(self.0);
        }
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn open(parent: HKEY, path: &[u16], rights: u32) -> Result<Key, u32> {
    let mut key = null_mut();
    let code = unsafe {
        RegOpenKeyExW(
            parent,
            path.as_ptr(),
            REG_OPTION_OPEN_LINK,
            rights,
            &mut key,
        )
    };
    if code == 0 { Ok(Key(key)) } else { Err(code) }
}

// REG_SZ ends at the first NUL. Some installers write a fixed-size
// buffer, including unrelated bytes after the terminator.
fn registry_text(raw: &[u16]) -> Option<String> {
    let end = raw.iter().position(|u| *u == 0)?;
    clean(&raw[..end])
}
fn clean(s: &[u16]) -> Option<String> {
    let text = String::from_utf16(s).ok()?;
    if text
        .chars()
        .any(|c| c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
    {
        return None;
    }
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}
impl Key {
    fn text(&self, name: &str) -> Option<String> {
        let mut bytes = [0u16; 1024];
        let mut size = size_of_val(&bytes) as u32;
        let code = unsafe {
            RegGetValueW(
                self.0,
                null(),
                wide(name).as_ptr(),
                RRF_NOEXPAND | RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ,
                null_mut(),
                bytes.as_mut_ptr().cast(),
                &mut size,
            )
        };
        if code != 0 || size < 2 || !size.is_multiple_of(2) || size as usize > size_of_val(&bytes) {
            return None;
        }
        registry_text(&bytes[..size as usize / 2])
    }
    fn number(&self, name: &str) -> Option<u32> {
        let mut raw = 0u32;
        let mut size = 4;
        if unsafe {
            RegGetValueW(
                self.0,
                null(),
                wide(name).as_ptr(),
                RRF_RT_REG_DWORD,
                null_mut(),
                (&mut raw as *mut u32).cast(),
                &mut size,
            )
        } == 0
            && size == 4
        {
            Some(raw)
        } else {
            self.text(name)?.parse().ok()
        }
    }
}

#[derive(Serialize)]
struct Application {
    name: String,
    version: Option<String>,
    publisher: Option<String>,
    location: Option<String>,
    estimated: Option<u64>,
    observed: Option<u32>,
    user: bool,
    view32: bool,
}
fn location(text: String) -> Option<String> {
    let path = text.trim_matches('"');
    let bytes = path.as_bytes();
    if bytes.len() < 3
        || !bytes[0].is_ascii_alphabetic()
        || &bytes[1..3] != b":\\"
        || path[3..].contains([':', '"', '?', '*', '|', '<', '>'])
    {
        return None;
    }
    Some(path.to_owned())
}
#[derive(Default, Serialize)]
pub struct Inventory {
    rows: Vec<Application>,
    partial: bool,
    sampled: bool,
    incomplete: bool,
}

fn list(live: impl Fn() -> bool) -> Result<Inventory, ()> {
    let mut result = Inventory::default();
    let mut remaining = 2_000_000usize;
    for (hive, user) in [(HKEY_LOCAL_MACHINE, false), (HKEY_CURRENT_USER, true)] {
        for (root, view32) in [
            (
                r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
                false,
            ),
            (
                r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
                true,
            ),
        ] {
            let key = match open(hive, &wide(root), KEY_ENUMERATE_SUB_KEYS) {
                Ok(k) => k,
                Err(ERROR_FILE_NOT_FOUND) => continue,
                Err(_) => {
                    result.partial = true;
                    continue;
                }
            };
            for i in 0..=4096 {
                if i % 32 == 0 && !live() {
                    return Err(());
                }
                let mut child = [0u16; 257];
                let mut len = child.len() as u32;
                let code = unsafe {
                    RegEnumKeyExW(
                        key.0,
                        i,
                        child.as_mut_ptr(),
                        &mut len,
                        null(),
                        null_mut(),
                        null_mut(),
                        null_mut(),
                    )
                };
                if code == ERROR_NO_MORE_ITEMS {
                    break;
                }
                if code != 0
                    || i == 4096
                    || len == 0
                    || len >= 257
                    || child[..len as usize].contains(&(b'\\' as u16))
                {
                    result.partial = true;
                    break;
                }
                let Ok(app) = open(key.0, &child, KEY_QUERY_VALUE) else {
                    result.partial = true;
                    continue;
                };
                if app.number("SystemComponent") == Some(1) {
                    continue;
                }
                let Some(name) = app.text("DisplayName") else {
                    continue;
                };
                let version = app.text("DisplayVersion");
                let publisher = app.text("Publisher");
                let location = app.text("InstallLocation").and_then(location);
                let cost = name.len()
                    + [&version, &publisher, &location]
                        .into_iter()
                        .flatten()
                        .map(String::len)
                        .sum::<usize>();
                if cost > remaining || result.rows.len() >= 4096 {
                    result.partial = true;
                    break;
                }
                remaining -= cost;
                result.rows.push(Application {
                    name,
                    version,
                    publisher,
                    location,
                    observed: None,
                    estimated: app
                        .number("EstimatedSize")
                        .filter(|n| *n > 0)
                        .map(|n| u64::from(n) * 1024),
                    user,
                    view32,
                });
            }
        }
    }
    result
        .rows
        .sort_by(|a, b| (&a.name, &a.version).cmp(&(&b.name, &b.version)));
    if live() { Ok(result) } else { Err(()) }
}
fn visible(w: &tauri::WebviewWindow, d: &Desktop) -> bool {
    w.label() == "main"
        && w.is_visible().unwrap_or(false)
        && d.job.lock().is_ok_and(|j| !j.paused && !j.quitting)
}

mod usage;
use wumode_core::cache;
fn cache_error(err: impl std::fmt::Display) -> &'static str {
    match err.to_string().as_str() {
        "redirected" => "redirected",
        "changed" => "changed",
        "incomplete preview" => "partial",
        "no pip" | "missing cli" => "missing",
        _ => "unavailable",
    }
}

#[tauri::command]
pub async fn cache_apply(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    kind: cache::Kind,
) -> Result<Option<cache::Receipt>, &'static str> {
    let d = Arc::clone(state.inner());
    let generation = d.app_generation.load(std::sync::atomic::Ordering::Acquire);
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = d.candidates.try_lock().map_err(|_| "unavailable")?;
        let live = || {
            generation == d.app_generation.load(std::sync::atomic::Ordering::Acquire)
                && visible(&window, &d)
                && d.job.lock().is_ok_and(|j| !j.delegated())
        };
        let image = worker_image().map_err(|_| "unavailable")?;
        let permitted = || wumode_core::cleanup::cache_permitted(&d.dir, kind).unwrap_or(false);
        if !permitted() {
            return Err("protected");
        }
        cache::apply(kind, &image, live, |msg| {
            cleanup::confirm_action(&window, msg, windows_sys::w!("确认缓存操作")) && permitted()
        })
        .map_err(cache_error)
    })
    .await
    .map_err(|_| "unavailable")?
}

#[tauri::command]
pub async fn cache_preview(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    kind: cache::Kind,
) -> Result<Option<cache::Preview>, &'static str> {
    let desktop = Arc::clone(state.inner());
    let generation = desktop
        .app_generation
        .load(std::sync::atomic::Ordering::Acquire);
    tauri::async_runtime::spawn_blocking(move || preview(&desktop, &window, generation, kind))
        .await
        .map_err(|_| "unavailable")?
}

fn preview(
    desktop: &Desktop,
    window: &tauri::WebviewWindow,
    generation: u64,
    kind: cache::Kind,
) -> Result<Option<cache::Preview>, &'static str> {
    let _guard = desktop.candidates.try_lock().map_err(|_| "unavailable")?;
    let live = || {
        generation
            == desktop
                .app_generation
                .load(std::sync::atomic::Ordering::Acquire)
            && visible(window, desktop)
    };
    let message = format!(
        "仅统计当前用户 AppData\\Local\\{} 的文件数与逻辑大小，并检查常用安装位置？不读取内容、不执行缓存命令、不清理文件。",
        kind.location()
    );
    if !live()
        || !cleanup::confirm_action(window, &message, windows_sys::w!("缓存只读预览"))
        || !live()
    {
        return Ok(None);
    }
    let image = worker_image().map_err(|_| "unavailable")?;
    let result = cache::preview(kind, &image, live).map_err(cache_error)?;
    if !live() {
        return Err("unavailable");
    }
    Ok(Some(result))
}

#[tauri::command]
pub async fn installed(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    usage: Option<bool>,
) -> Result<Option<Inventory>, ()> {
    let desktop = Arc::clone(state.inner());
    let generation = desktop
        .app_generation
        .load(std::sync::atomic::Ordering::Acquire);
    tauri::async_runtime::spawn_blocking(move || {
        inspect(&desktop, &window, usage == Some(true), generation)
    })
    .await
    .map_err(|_| ())?
}

fn inspect(
    desktop: &Desktop,
    window: &tauri::WebviewWindow,
    usage: bool,
    generation: u64,
) -> Result<Option<Inventory>, ()> {
    let _guard = desktop.candidates.try_lock().map_err(|_| ())?;
    let live = || {
        visible(window, desktop)
            && generation
                == desktop
                    .app_generation
                    .load(std::sync::atomic::Ordering::Acquire)
    };
    let message = if usage {
        "读取本机安装登记并一次性核对可访问进程的程序路径？仅显示各安装目录下观察到的进程数，不读取命令行、会话或文件内容，不停止程序。"
    } else {
        "仅在本页显示当前用户与系统登记的软件名称、版本、发布者、估算大小和安装位置？不会读取卸载命令、扫描安装目录或上传清单。"
    };
    if !live()
        || !cleanup::confirm_action(window, message, windows_sys::w!("读取本机安装清单"))
        || !live()
    {
        return Ok(None);
    }
    let mut report = list(live)?;
    if usage {
        usage::sample(&mut report, live)?;
    }
    if !live() {
        return Err(());
    }
    Ok(Some(report))
}

#[tauri::command]
pub fn clear_installed(state: State<'_, Arc<Desktop>>, window: tauri::WebviewWindow) {
    if window.label() == "main" {
        state
            .app_generation
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
    }
}

#[tauri::command]
pub fn app_settings(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
) -> Result<bool, ()> {
    if !visible(&window, &state)
        || !cleanup::confirm_action(
            &window,
            "打开 Windows 已安装应用设置？任何更改均由你在系统设置中操作。",
            windows_sys::w!("系统设置"),
        )
        || !visible(&window, &state)
    {
        return Ok(false);
    }
    open_installed_apps(window.hwnd().map_err(|_| ())?.0)
}

fn open_installed_apps(owner: windows_sys::Win32::Foundation::HWND) -> Result<bool, ()> {
    let result = unsafe {
        windows_sys::Win32::UI::Shell::ShellExecuteW(
            owner,
            windows_sys::w!("open"),
            windows_sys::w!("ms-settings:appsfeatures"),
            null(),
            null(),
            1,
        )
    };
    if (result as isize) > 32 {
        Ok(true)
    } else {
        Err(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn registry_strings_are_data_only() {
        assert_eq!(
            location(r#""C:\中文 目录\Demo""#.into()).unwrap(),
            r"C:\中文 目录\Demo"
        );
        for bad in [
            r"\\remote\app",
            r"%USERPROFILE%\bin",
            r"C:\app:stream",
            r#"C:\bin" --arg"#,
        ] {
            assert!(location(bad.to_owned()).is_none());
        }
        assert!(clean(&[65, 0, 66]).is_none());
        assert_eq!(registry_text(&[65, 0, 66, 0xd800, 0]).as_deref(), Some("A"));
        assert!(registry_text(&[65, 66]).is_none());
        assert!(clean(&[0x202e, 65]).is_none());
        assert!(clean(&[0xd800]).is_none());
    }
    #[test]
    #[ignore = "read-only local aggregate comparison"]
    fn installed_totals() {
        let data = list(|| true).unwrap();
        let unique = data
            .rows
            .iter()
            .map(|r| (&r.name, &r.version))
            .collect::<std::collections::BTreeSet<_>>();
        assert!(!unique.is_empty());
        // A single digest per column, scoped to this comparison. Never emit
        // values, identifiers or fingerprints from a user's registry.
        if let Ok(expected) = wumode_core::names::env_var("WUMODE_TEST_INSTALL_COLUMNS", "WITCHUP_TEST_INSTALL_COLUMNS") {
            use sha2::{Digest, Sha256};
            let mut rows = std::collections::BTreeMap::new();
            for app in &data.rows {
                rows.insert((&app.name, &app.version), app);
            }
            let mut digests: [Sha256; 5] = std::array::from_fn(|_| Sha256::new());
            for app in rows.values() {
                let size = app.estimated.unwrap_or_default().to_string();
                let fields = [
                    app.name.as_str(),
                    app.version.as_deref().unwrap_or_default(),
                    app.location.as_deref().unwrap_or_default(),
                    app.publisher.as_deref().unwrap_or_default(),
                    size.as_str(),
                ];
                for (digest, field) in digests.iter_mut().zip(fields) {
                    digest.update((field.len() as u64).to_le_bytes());
                    digest.update(field.as_bytes());
                }
            }
            let actual = digests.map(|digest| format!("{:x}", digest.finalize()));
            let matched = actual
                .iter()
                .zip(expected.split(','))
                .map(|(a, b)| if a == b { '1' } else { '0' })
                .collect::<String>();
            println!("fields {matched}");
        }
        println!(
            "aggregate {} {} {}",
            data.rows.len(),
            unique.len(),
            data.partial
        );
    }
}
#[cfg(all(test, feature = "smoke"))]
#[test]
#[ignore = "interactive Windows shell launch, fixed installed apps page only"]
fn interactive_installed_apps() {
    assert_eq!(
        wumode_core::names::env_var("WUMODE_SHELL_FIXTURE", "WITCHUP_SHELL_FIXTURE").as_deref(),
        Ok("temporary-report-and-settings")
    );
    assert_eq!(open_installed_apps(null_mut()), Ok(true));
}
