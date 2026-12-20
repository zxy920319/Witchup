//! Only the exact signed installation owns its login entry. Never modify legacy entries.
use super::*;
use std::io;
use winreg::{
    HKCU, RegKey,
    enums::{KEY_QUERY_VALUE, KEY_SET_VALUE},
    transaction::Transaction,
    types::ToRegValue,
};
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const NAME: &str = "Witchup Desktop";
fn command(path: &str) -> Option<String> {
    let cmd = format!("\"{path}\"");
    (path.ends_with(r"\witchup-desktop.exe")
        && !path.starts_with('\\')
        && !path.contains(['"', '%'])
        && !path.chars().any(char::is_control)
        && cmd.encode_utf16().count() < 260)
        .then_some(cmd)
}
fn present(key: &RegKey, name: &str, cmd: &str) -> io::Result<bool> {
    match key.get_raw_value(name) {
        Ok(v) if v == cmd.to_reg_value() => Ok(true),
        Ok(_) => Err(io::Error::other("different login entry")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}
fn apply(key: &RegKey, cmd: &str, enable: bool) -> io::Result<()> {
    if present(key, NAME, cmd)? == enable {
        return Ok(());
    }
    if enable {
        for other in ["Witchup Vault", "DiskSense", "Witchup Assistant", "Witchup"] {
            if present(key, other, cmd)? {
                return Err(io::Error::other("legacy login entry"));
            }
        }
        key.set_value(NAME, &cmd)?;
    } else {
        key.delete_value(NAME)?
    }
    if present(key, NAME, cmd)? != enable {
        return Err(io::Error::other("verification failed"));
    }
    Ok(())
}
#[tauri::command]
pub async fn login_entry(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<Desktop>>,
    enable: Option<bool>,
) -> Result<bool, String> {
    let d = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || edit(&window, &d, enable))
        .await
        .map_err(|_| "登录设置中断")?
}
fn edit(w: &tauri::WebviewWindow, d: &Desktop, enable: Option<bool>) -> Result<bool, String> {
    let visible = || w.label() == "main" && w.is_visible().unwrap_or(false);
    if !visible() || cfg!(feature = "smoke") {
        return Err("当前窗口不可用".into());
    }
    let _guard = d.candidates.try_lock().map_err(|_| "请稍后重试")?;
    let cmd = std::env::current_exe()
        .ok()
        .and_then(|p| command(p.to_str()?))
        .ok_or("程序路径不适用")?;
    let read = || {
        HKCU.open_subkey_with_flags(RUN, KEY_QUERY_VALUE)
            .and_then(|key| present(&key, NAME, &cmd))
            .map_err(|_| "登录项不可用或属于其他安装".to_string())
    };
    let before = read()?;
    let Some(on) = enable else { return Ok(before) };
    if before == on {
        return Ok(before);
    }
    let note = if on {
        "登录 Windows 时打开此应用？不自动授予文件或工具权限。"
    } else {
        "移除此应用的登录启动项？"
    };
    if !cleanup::confirm_action(
        w,
        &format!("{note}\n{cmd}"),
        windows_sys::w!("确认登录启动设置"),
    ) || !visible()
    {
        return read();
    }
    let _pins = if on {
        if cfg!(debug_assertions) {
            return Err("开发版本不能启用登录启动".into());
        }
        worker_image().map_err(|_| "文件组件未验证")?;
        Some(
            witchup_core::tools::package::signed_desktop(WORKER_CERT.ok_or("缺少签名")?)
                .map_err(|_| "签名未核验")?,
        )
    } else {
        None
    };
    let tx = Transaction::new().map_err(|_| "系统不支持安全修改")?;
    let key = HKCU
        .open_subkey_transacted_with_flags(RUN, &tx, KEY_QUERY_VALUE | KEY_SET_VALUE)
        .map_err(|_| "登录项不可写")?;
    apply(&key, &cmd, on).map_err(|_| "其他安装或旧启动项冲突，未修改")?;
    if !visible() {
        return Err("已取消".into());
    }
    tx.commit().map_err(|_| "设置未确认，请重新读取")?;
    read()
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fixed_command() {
        assert_eq!(
            command(r"C:\Program Files\Witchup\witchup-desktop.exe").unwrap(),
            r#""C:\Program Files\Witchup\witchup-desktop.exe""#
        );
        for v in [
            r"\\remote\witchup-desktop.exe",
            r"C:\%PATH%\witchup-desktop.exe",
            r"C:\witchup-desktop.exe --anything",
        ] {
            assert!(command(v).is_none())
        }
    }
    #[test]
    #[ignore = "temporary transaction only, never touches the Run key"]
    fn isolated_registry() -> io::Result<()> {
        let path = format!(
            r"Software\WitchupTest-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let tx = Transaction::new()?;
        let (key, _) = HKCU.create_subkey_transacted(&path, &tx)?;
        let cmd = command(r"C:\fixture\witchup-desktop.exe").unwrap();
        for on in [true, true, false, false] {
            apply(&key, &cmd, on)?;
            assert_eq!(present(&key, NAME, &cmd)?, on)
        }
        key.set_value("Witchup Vault", &"other")?;
        assert!(apply(&key, &cmd, true).is_err());
        key.set_value(NAME, &"other")?;
        assert!(apply(&key, &cmd, false).is_err());
        drop(key);
        tx.rollback()?;
        assert!(HKCU.open_subkey(&path).is_err());
        Ok(())
    }
}
