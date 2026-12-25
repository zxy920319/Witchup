//! An explicit per-user setting. Never modify legacy entries.
use super::*;
use std::io;
use winreg::{
    HKCU, RegKey,
    enums::{KEY_QUERY_VALUE, KEY_SET_VALUE},
    transaction::Transaction,
    types::ToRegValue,
};
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const NAME: &str = "WuMode Desktop";
fn command(path: &str) -> Option<String> {
    let cmd = format!("\"{path}\"");
    (path.ends_with(r"\WuMode.exe")
        && path.as_bytes().get(1..3) == Some(b":\\")
        && path.as_bytes()[0].is_ascii_alphabetic()
        && !path[3..].contains([':', '/'])
        && !path.split('\\').any(|p| p == "." || p == "..")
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
const LEGACY_NAME: &str = "Witchup Desktop";

// Only follow the exact old per-user MSI command. Never create consent,
// reinterpret arguments, change legacy entries or clear Windows' disabled bit.
#[cfg(any(feature = "local-rc", test))]
fn migrate_registered(
    key: &RegKey,
    programs: &std::path::Path,
    old: &str,
    current: &str,
) -> io::Result<bool> {
    let Some(patch) = old.strip_prefix("0.1.").and_then(|v| v.parse::<u16>().ok()) else {
        return Ok(false);
    };
    let current_patch = current
        .strip_prefix("0.1.")
        .and_then(|v| v.parse::<u16>().ok());
    if patch < 42 || old != format!("0.1.{patch}") || current_patch.is_none_or(|v| patch >= v) {
        return Ok(false);
    }
    let target = |version: &str| {
        programs
            .join(format!("WuMode {version}"))
            .join("WuMode.exe")
            .to_str()
            .and_then(command)
            .ok_or_else(|| io::Error::other("invalid MSI path"))
    };
    let expected = target(old)?;
    match key.get_raw_value(NAME) {
        Ok(value) if value == expected.to_reg_value() => {}
        Ok(_) => return Ok(false),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e),
    }
    let new = target(current)?;
    key.set_value(NAME, &new)?;
    if !present(key, NAME, &new)? {
        return Err(io::Error::other("login migration unconfirmed"));
    }
    Ok(true)
}

#[cfg(feature = "local-rc")]
pub fn upgrade_login(old: &str) -> io::Result<()> {
    // main has already pinned this executable and verified its worker.
    let current = env!("CARGO_PKG_VERSION");
    let local = std::env::var_os("LOCALAPPDATA").ok_or_else(|| io::Error::other("no profile"))?;
    let programs = std::path::PathBuf::from(local).join("Programs");
    let expected = programs
        .join(format!("WuMode {current}"))
        .join("WuMode.exe");
    if std::env::current_exe()? != expected {
        return Err(io::Error::other("unexpected install directory"));
    }
    let tx = Transaction::new()?;
    let key =
        match HKCU.open_subkey_transacted_with_flags(RUN, &tx, KEY_QUERY_VALUE | KEY_SET_VALUE) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            result => result?,
        };
    if migrate_registered(&key, &programs, old, current)? {
        tx.commit()?;
    }
    Ok(())
}
fn apply(key: &RegKey, cmd: &str, enable: bool) -> io::Result<()> {
    let current = present(key, NAME, cmd)?;
    let legacy = present(key, LEGACY_NAME, cmd)?;
    if current == enable && !legacy {
        return Ok(());
    }
    if enable {
        for other in ["Witchup Vault", "DiskSense", "Witchup Assistant", "Witchup"] {
            if present(key, other, cmd)? {
                return Err(io::Error::other("legacy login entry"));
            }
        }
        if legacy {
            key.delete_value(LEGACY_NAME)?;
        }
        key.set_value(NAME, &cmd)?;
    } else {
        if current {
            key.delete_value(NAME)?;
        }
        if legacy {
            key.delete_value(LEGACY_NAME)?;
        }
    }
    if present(key, NAME, cmd)? != enable || present(key, LEGACY_NAME, cmd)? {
        return Err(io::Error::other("verification failed"));
    }
    Ok(())
}
fn previous(key: &RegKey) -> io::Result<String> {
    let (name, value) = match key.get_value::<String, _>(NAME) {
        Ok(value) => (NAME, value),
        Err(_) => (LEGACY_NAME, key.get_value::<String, _>(LEGACY_NAME)?),
    };
    let path = value
        .strip_prefix('"')
        .and_then(|v| v.strip_suffix('"'))
        .ok_or_else(|| io::Error::other("not quoted"))?;
    if command(path).as_deref() != Some(&value) || !present(key, name, &value)? {
        return Err(io::Error::other("unknown command"));
    }
    Ok(value)
}
fn replace(key: &RegKey, old: &str, new: &str) -> io::Result<()> {
    if previous(key)? != old {
        return Err(io::Error::other("changed"));
    }
    if key.get_value::<String, _>(NAME).is_ok() {
        key.delete_value(NAME)?;
    } else {
        key.delete_value(LEGACY_NAME)?;
    }
    apply(key, new, true)
}
#[derive(Serialize)]
pub struct LoginTarget {
    current: String,
    registered: Option<String>,
    matches: bool,
}
fn inspect_target(key: &RegKey, path: &str) -> Result<LoginTarget, String> {
    let cmd = command(path).ok_or("当前程序路径不适用")?;
    let registered = match present(key, NAME, &cmd) {
        Ok(true) => Some(path.to_owned()),
        Ok(false) => match present(key, LEGACY_NAME, &cmd) {
            Ok(true) => Some(path.to_owned()),
            Ok(false) => None,
            Err(_) => Some(
                previous(key)
                    .map_err(
                        |_| "无法识别 Windows 启动命令，已保留原项。请在 Windows 启动应用中核对。",
                    )?
                    .trim_matches('"')
                    .to_owned(),
            ),
        },
        Err(_) => Some(
            previous(key)
                .map_err(
                    |_| "无法识别 Windows 启动命令，已保留原项。请在 Windows 启动应用中核对。",
                )?
                .trim_matches('"')
                .to_owned(),
        ),
    };
    Ok(LoginTarget {
        matches: registered.as_deref() == Some(path),
        current: path.to_owned(),
        registered,
    })
}
#[tauri::command]
pub fn login_target(window: tauri::WebviewWindow) -> Result<LoginTarget, String> {
    if window.label() != "main" || !window.is_visible().unwrap_or(false) || cfg!(feature = "smoke")
    {
        return Err("请在 WuMode 主窗口检查。".into());
    }
    let path = std::env::current_exe().map_err(|_| "无法读取当前程序位置")?;
    let key = HKCU
        .open_subkey_with_flags(RUN, KEY_QUERY_VALUE)
        .map_err(|_| "无法读取 Windows 登录启动项")?;
    inspect_target(&key, path.to_str().ok_or("无法读取当前路径")?)
}
#[tauri::command]
pub async fn login_entry(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<Desktop>>,
    enable: Option<bool>,
    repair: Option<bool>,
) -> Result<bool, String> {
    let d = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || edit(&window, &d, enable, repair == Some(true)))
        .await
        .map_err(|_| "登录设置中断")?
}
fn edit(
    w: &tauri::WebviewWindow,
    d: &Desktop,
    enable: Option<bool>,
    repair: bool,
) -> Result<bool, String> {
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
            .and_then(|key| login_enabled(&key, &cmd))
            .map_err(|_| "登录项不可用或属于其他安装".to_string())
    };
    let old = if repair && enable == Some(true) {
        Some(
            HKCU.open_subkey_with_flags(RUN, KEY_QUERY_VALUE)
                .and_then(|k| previous(&k))
                .map_err(|_| "无法识别原登录命令，已保留")?,
        )
    } else {
        None
    };
    let before = match &old {
        Some(v) => v == &cmd,
        None => read()?,
    };
    let Some(on) = enable else { return Ok(before) };
    if before == on {
        return Ok(before);
    }
    let note = if on && WORKER_CERT.is_none() {
        "此构建未配置正式签名校验。登录 Windows 时打开下列本机程序？只在你信任该目录且能防止程序被替换时启用。不授权文件或工具访问。"
    } else if on {
        "登录 Windows 时打开此应用？不自动授予文件或工具权限。"
    } else {
        "移除此应用的登录启动项？"
    };
    let prompt = match &old {
        Some(v) => format!("将登录项从 {v} 改到当前安装？\n{note}\n{cmd}"),
        None => format!("{note}\n{cmd}"),
    };
    if !cleanup::confirm_action(w, &prompt, windows_sys::w!("确认登录启动设置")) || !visible()
    {
        return read();
    }
    let _pins = if on {
        worker_image().map_err(|_| "文件组件未验证")?;
        Some(
            wumode_core::tools::package::login_image(WORKER_CERT)
                .map_err(|_| "当前程序路径、身份或签名未核验")?,
        )
    } else {
        None
    };
    let tx = Transaction::new().map_err(|_| "系统不支持安全修改")?;
    let key = HKCU
        .open_subkey_transacted_with_flags(RUN, &tx, KEY_QUERY_VALUE | KEY_SET_VALUE)
        .map_err(|_| "登录项不可写")?;
    match old {
        Some(v) => replace(&key, &v, &cmd),
        None => apply(&key, &cmd, on),
    }
    .map_err(|_| "其他安装或旧启动项冲突，未修改")?;
    if !visible() {
        return Err("已取消".into());
    }
    tx.commit().map_err(|_| "设置未确认，请重新读取")?;
    read()
}
fn login_enabled(key: &RegKey, cmd: &str) -> io::Result<bool> {
    if present(key, NAME, cmd)? {
        return Ok(true);
    }
    present(key, LEGACY_NAME, cmd)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn upgrade_preserves_opt_out_and_unrelated_paths() -> io::Result<()> {
        let tx = Transaction::new()?;
        let (key, _) = HKCU.create_subkey_transacted(
            format!("Software\\WuModeUpgradeTest{}", std::process::id()),
            &tx,
        )?;
        let programs = std::path::Path::new(r"C:\Profile\Programs");
        let migrate = |old| migrate_registered(&key, programs, old, "0.1.49");
        assert!(!migrate("0.1.48")?);
        assert!(key.get_raw_value(NAME).is_err());
        let other = r#""D:\Programs\WuMode 0.1.48\WuMode.exe""#;
        key.set_value(NAME, &other)?;
        assert!(!migrate("0.1.48")?);
        assert!(present(&key, NAME, other)?);
        let old = r#""C:\Profile\Programs\WuMode 0.1.48\WuMode.exe""#;
        key.set_value(NAME, &old)?;
        assert!(!migrate("0.1.47")?);
        assert!(!migrate_registered(&key, programs, "0.1.48", "0.1.47")?);
        assert!(!migrate(r"0.1.48\..")?);
        assert!(migrate("0.1.48")?);
        assert!(present(
            &key,
            NAME,
            r#""C:\Profile\Programs\WuMode 0.1.49\WuMode.exe""#
        )?);
        assert!(!migrate("0.1.48")?);
        tx.rollback()
    }
    #[test]
    fn fixed_command() {
        assert_eq!(
            command(r"C:\Program Files\Witchup\WuMode.exe").unwrap(),
            r#""C:\Program Files\Witchup\WuMode.exe""#
        );
        for v in [
            r"\\remote\WuMode.exe",
            r"C:\%PATH%\WuMode.exe",
            r"C:\WuMode.exe --anything",
            r"folder\WuMode.exe",
            r"C:\..\WuMode.exe",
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
        let cmd = command(r"C:\fixture\WuMode.exe").unwrap();
        for on in [true, true, false, false] {
            apply(&key, &cmd, on)?;
            assert_eq!(present(&key, NAME, &cmd)?, on)
        }
        let moved = command(r"D:\fixture\WuMode.exe").unwrap();
        apply(&key, &cmd, true)?;
        replace(&key, &cmd, &moved)?;
        assert!(replace(&key, &cmd, &moved).is_err());
        assert!(present(&key, NAME, &moved)?);
        apply(&key, &moved, false)?;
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
fn handler(root: &RegKey, path: &str, image: &str) -> io::Result<&'static str> {
    let k = match root.open_subkey(path) {
        Ok(k) => k,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok("missing"),
        Err(e) => return Err(e),
    };
    let exact = || -> io::Result<bool> {
        let shell = k.open_subkey("shell")?;
        let verb = shell.open_subkey("open")?;
        let command = verb.open_subkey("command")?;
        let expected = format!(r#""{image}" open-uri "%1""#);
        let empty = |key: &RegKey, name: &str| {
            key.get_raw_value(name)
                .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
        };
        Ok(present(&k, "URL Protocol", "")?
            && present(&command, "", &expected)?
            && empty(&command, "DelegateExecute")
            && empty(&verb, "ExplorerCommandHandler")
            && empty(&shell, "")
            && verb
                .open_subkey("ddeexec")
                .is_err_and(|e| e.kind() == io::ErrorKind::NotFound))
    };
    Ok(if exact().unwrap_or(false) {
        "verified"
    } else {
        "conflict"
    })
}
fn current_handler(image: &str) -> wumode_core::Result<&'static str> {
    let check = |scheme: &str| -> io::Result<&'static str> {
        let local = handler(HKCU, &format!(r"Software\Classes\{scheme}"), image)?;
        let effective = handler(winreg::HKCR, scheme, image)?;
        Ok(if local == effective {
            local
        } else {
            "conflict"
        })
    };
    let current = check(wumode_core::names::URI_SCHEME)?;
    if current != "verified" {
        return Ok(current);
    }
    // The CLI now registers both schemes. Do not report the pair as ready
    // while legacy links still point at a missing or replaced old client.
    if check(wumode_core::names::LEGACY_URI_SCHEME)? == "verified" {
        Ok("verified")
    } else {
        Ok("missing")
    }
}
#[tauri::command]
pub async fn uri_entry(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<Desktop>>,
    register: bool,
) -> Result<&'static str, String> {
    let d = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move||{
 let live=||window.label()=="main"&&window.is_visible().unwrap_or(false)&&crate::product_enabled()&&!cfg!(feature="smoke");
 if !live(){return Err("窗口不可用".to_owned())}
 let _guard=d.candidates.try_lock().map_err(|_|"请稍后再试")?;
  wumode_core::tools::skill_sync::uri_handler(current_handler,register,|p|cleanup::confirm_action(&window,&format!("允许此 CLI 为当前 Windows 用户注册 WuMode / Witchup 链接？今后浏览器可请求启动 CLI。本次不打开链接。\n{p}"),windows_sys::w!("确认注册启动器")),live).map_err(|_|"无法核验 CLI 或注册结果，请重新检查。".to_owned())
 }).await.map_err(|_|"操作中断")?
}
#[test]
#[ignore = "reads only the registered handler and verifies pinned CLI, no activation"]
fn installed_handler_readonly() -> wumode_core::Result<()> {
    let state =
        wumode_core::tools::skill_sync::uri_handler(current_handler, false, |_| panic!(), || true)?;
    println!("handler={state}");
    Ok(())
}
#[test]
#[ignore = "isolated transaction without shell registration"]
fn handler_fixture() -> io::Result<()> {
    let tx = Transaction::new()?;
    let path = format!(r"Software\WitchupURI{}", std::process::id());
    let (base, _) = HKCU.create_subkey_transacted(path, &tx)?;
    let image = r"C:\Example Folder\witchup.exe";
    assert_eq!(handler(&base, "fixture", image)?, "missing");
    let (k, _) = base.create_subkey("fixture")?;
    k.set_value("URL Protocol", &"")?;
    let (cmd, _) = k.create_subkey(r"shell\open\command")?;
    cmd.set_value("", &r#""C:\old\witchup.exe" open-uri "%1""#)?;
    assert_eq!(handler(&base, "fixture", image)?, "conflict");
    cmd.set_value("", &format!(r#""{image}" open-uri "%1""#))?;
    assert_eq!(handler(&base, "fixture", image)?, "verified");
    cmd.set_value("DelegateExecute", &"other")?;
    assert_eq!(handler(&base, "fixture", image)?, "conflict");
    tx.rollback()
}

#[test]
fn login_target_distinguishes_disabled_same_other_and_unknown() -> io::Result<()> {
    let tx = Transaction::new()?;
    let (key, _) = HKCU.create_subkey_transacted(
        format!("Software\\WitchupLoginCheck{}", std::process::id()),
        &tx,
    )?;
    let current = r"C:\App\WuMode.exe";
    assert!(inspect_target(&key, current).unwrap().registered.is_none());
    key.set_value(NAME, &command(current).unwrap())?;
    assert!(inspect_target(&key, current).unwrap().matches);
    let other = r"C:\Old\WuMode.exe";
    key.set_value(NAME, &command(other).unwrap())?;
    let result = inspect_target(&key, current).unwrap();
    assert!(!result.matches);
    assert_eq!(result.registered.as_deref(), Some(other));
    key.set_value(NAME, &"unrecognized")?;
    assert!(inspect_target(&key, current).is_err());
    key.delete_value(NAME)?;
    key.set_value(LEGACY_NAME, &command(current).unwrap())?;
    assert!(login_enabled(&key, &command(current).unwrap())?);
    assert_eq!(previous(&key)?, command(current).unwrap());
    assert!(inspect_target(&key, current).unwrap().matches);
    replace(&key, &command(current).unwrap(), &command(other).unwrap())?;
    assert!(present(&key, NAME, &command(other).unwrap())?);
    assert!(!present(&key, LEGACY_NAME, &command(other).unwrap())?);
    tx.rollback()
}
