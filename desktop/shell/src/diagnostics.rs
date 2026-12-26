use super::*;
use wumode_core::tools::{ALL, Status, Tool, package::Package};

pub(super) fn instances(d: &Desktop, refresh: bool) -> Result<serde_json::Value, ()> {
    let active =
        || crate::product_enabled() && d.job.lock().is_ok_and(|j| !j.quitting && !j.paused);
    if !active() {
        return Err(());
    }
    let result = model_settings::assistant::tool_instances(&d.dir, refresh).map_err(|_| ())?;
    active().then_some(result).ok_or(())
}

#[tauri::command]
pub async fn tool_instances(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    refresh: bool,
) -> Result<serde_json::Value, ()> {
    if window.label() != "main" || !window.is_visible().unwrap_or(false) {
        return Err(());
    }
    let desktop = state.inner().clone();
    let result = tauri::async_runtime::spawn_blocking(move || instances(&desktop, refresh))
        .await
        .map_err(|_| ())??;
    window
        .is_visible()
        .unwrap_or(false)
        .then_some(result)
        .ok_or(())
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    Default,
    Select,
    Recheck,
}

#[derive(Serialize)]
pub struct Finding {
    tool: &'static str,
    status: &'static str,
    version: Option<&'static str>,
    source: &'static str,
}

fn describe(tool: Tool, package: Option<&Package>) -> Finding {
    let (version, source) = tool.profile().unzip();
    let verified = package.is_some_and(|p| p.tool() == tool && p.recheck().is_ok());
    Finding {
        tool: tool.name(),
        status: if verified {
            "verified"
        } else if source.is_some() {
            "unverified"
        } else {
            "unsupported"
        },
        version: version.filter(|_| verified),
        source: source.unwrap_or("未适配"),
    }
}

// Diagnostics never supply a package, executable or arguments to the scheduler.
// Only a native dialog can display or select paths. No credential probes.
#[tauri::command]
pub async fn inspect_install(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    tool: String,
    action: Action,
) -> Result<Option<Finding>, ()> {
    let tool = ALL
        .into_iter()
        .chain([Tool::Grok, Tool::Codebuddy])
        .find(|t| t.name() == tool)
        .ok_or(())?;
    let desktop = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || inspect(desktop, window, tool, action))
        .await
        .map_err(|_| ())?
}
fn inspect(
    desktop: Arc<Desktop>,
    window: tauri::WebviewWindow,
    tool: Tool,
    action: Action,
) -> Result<Option<Finding>, ()> {
    let visible = || {
        window.label() == "main"
            && window.is_visible().unwrap_or(false)
            && desktop.job.lock().is_ok_and(|j| !j.paused && !j.quitting)
    };
    if !visible() {
        return Err(());
    }
    let mut candidates = desktop.candidates.try_lock().map_err(|_| ())?;
    let confirm = |message: &str| {
        visible()
            && cleanup::confirm_action(&window, message, "本机工具检查")
            && visible()
    };
    let name = tool.name();
    let finding = if tool == Tool::Codebuddy {
        // This route has no pinned package, so candidate selection and
        // recheck do not apply; every action only probes the fixed command.
        if !confirm(&format!(
            "检查本机 CodeBuddy 命令行与无头开关？不会启动对话或读取登录信息。"
        )) {
            return Ok(None);
        }
        let ready = wumode_core::tools::harness::codebuddy_available().unwrap_or(false);
        Finding {
            tool: name,
            status: if ready { "path_verified" } else { "unverified" },
            version: None,
            source: "CodeBuddy on PATH",
        }
    } else if matches!(action, Action::Default) {
        if tool.profile().is_none() {
            return Ok(Some(describe(tool, None)));
        }
        if !confirm(&format!(
            "检查 {name} 的固定安装位置、签名与文件完整性？不会启动工具或读取登录信息。"
        )) {
            return Ok(None);
        }
        let package = Package::verify(tool).ok();
        if let Some(p) = &package
            && !confirm(&format!(
                "已核对 {name} 的安装文件。显示本次检查结果？\n{}\n仅供核对，执行时仍需单独授权。",
                p.executable().display()
            ))
        {
            return Ok(None);
        }
        describe(tool, package.as_ref())
    } else {
        if matches!(action, Action::Select) {
            let Some(path) = rfd::FileDialog::new().set_parent(&window)
                .set_title(crate::language::text(format!("选择 {name} 候选程序")))
                .add_filter("本地程序", &["exe", "cmd", "bat"])
                .pick_file()
            else {
                return Ok(None);
            };
            let label = path.to_str().ok_or(())?;
            if label.chars().any(char::is_control) {
                return Err(());
            }
            if !confirm(&format!(
                "仅在本次运行中记录 {name} 候选文件的位置与指纹？不会执行或替换默认程序。\n{label}"
            )) {
                return Ok(None);
            }
            candidates
                .register(tool, &path, "unknown", true)
                .map_err(|_| ())?;
        } else if let Some(path) = candidates.selected(tool)
            && !confirm(&format!(
                "重新核对 {name} 候选文件的身份与内容？\n{}",
                path.display()
            ))
        {
            return Ok(None);
        }
        let status = match candidates.check(tool) {
            Status::Missing => "missing",
            Status::Disabled => "disabled",
            Status::Changed => "changed",
            Status::WrapperUnverified => "wrapper",
            Status::ProtocolUnverified | Status::IsolationUnverified => "candidate",
        };
        Finding {
            tool: name,
            status,
            version: None,
            source: "本机自选",
        }
    };
    if !visible() {
        return Err(());
    }
    Ok(Some(finding))
}

#[derive(Serialize)]
pub struct Capacity {
    drive: char,
    total: Option<String>,
    free: Option<String>,
}

fn capacities(paths: Vec<PathBuf>) -> Result<Vec<Capacity>, ()> {
    grouped_capacity(paths, |path| {
        Grant::local(path, &[], false).ok()?.capacity().ok()
    })
}

fn grouped_capacity(
    paths: Vec<PathBuf>,
    read: impl Fn(&std::path::Path) -> Option<(char, u64, u64)>,
) -> Result<Vec<Capacity>, ()> {
    use std::path::{Component, Prefix};
    if paths.is_empty() || paths.len() > 16 {
        return Err(());
    }
    let mut volumes = std::collections::BTreeMap::new();
    for path in paths {
        let Some(Component::Prefix(prefix)) = path.components().next() else {
            return Err(());
        };
        let (Prefix::Disk(letter) | Prefix::VerbatimDisk(letter)) = prefix.kind() else {
            return Err(());
        };
        if !path.is_absolute() || !letter.is_ascii_alphabetic() {
            return Err(());
        }
        let drive = char::from(letter.to_ascii_uppercase());
        // A failed selection invalidates the entire drive for this snapshot.
        let sample = read(&path).filter(|(id, total, free)| {
            id.to_ascii_uppercase() == drive && *total > 0 && free <= total
        });
        if sample.is_none() || !volumes.contains_key(&drive) {
            volumes.insert(
                drive,
                Capacity {
                    drive,
                    total: sample.map(|(_, total, _)| total.to_string()),
                    free: sample.map(|(_, _, free)| free.to_string()),
                },
            );
        }
    }
    Ok(volumes.into_values().collect())
}

#[tauri::command]
pub async fn selected_capacity(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
) -> Result<Option<Vec<Capacity>>, ()> {
    let desktop = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || {
        let visible = || {
            window.label() == "main"
                && window.is_visible().unwrap_or(false)
                && desktop.job.lock().is_ok_and(|j| !j.paused && !j.quitting)
        };
        let _guard = desktop.candidates.try_lock().map_err(|_| ())?;
        if !visible() {
            return Err(());
        }
        let Some(paths) = rfd::FileDialog::new().set_parent(&window)
            .set_title(crate::language::text("选择本机目录，仅查询所在盘容量，不扫描内容"))
            .pick_folders()
        else {
            return Ok(None);
        };
        if !visible() {
            return Err(());
        }
        let volumes = capacities(paths)?;
        if !visible() {
            return Err(());
        }
        Ok(Some(volumes))
    })
    .await
    .map_err(|_| ())?
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn quota_snapshot_fails_closed() {
        let dir = std::env::current_dir().unwrap();
        assert_eq!(capacities(vec![dir.clone(), dir.clone()]).unwrap().len(), 1);
        for paths in [
            vec![dir.clone(), dir.join("missing-capacity-fixture")],
            vec![dir.join("missing-capacity-fixture"), dir.clone()],
        ] {
            let rows = capacities(paths).unwrap();
            assert_eq!(rows.len(), 1);
            assert!(rows[0].total.is_none() && rows[0].free.is_none());
        }
        assert!(capacities(vec![dir; 17]).is_err());
        assert!(capacities(vec![]).is_err());
    }
    #[test]
    fn independent_drive_failures() {
        for online in [true, false, true] {
            let rows = grouped_capacity(
                vec![
                    PathBuf::from(r"D:\a"),
                    PathBuf::from(r"C:\b"),
                    PathBuf::from(r"C:\c"),
                ],
                |p| {
                    if p.starts_with(r"C:\") {
                        Some(('C', 100, 40))
                    } else {
                        online.then_some(('D', 200, 15))
                    }
                },
            )
            .unwrap();
            assert_eq!(rows.len(), 2);
            assert_eq!((rows[0].drive, rows[0].free.as_deref()), ('C', Some("40")));
            assert_eq!(
                (rows[1].drive, rows[1].free.as_deref()),
                ('D', online.then_some("15"))
            );
            assert_eq!(rows[1].total.as_deref(), online.then_some("200"));
        }
        assert!(grouped_capacity(vec![PathBuf::from(r"\\host\share")], |_| panic!()).is_err());
    }
    #[test]
    #[ignore = "explicit local C and D comparison"]
    fn capacity_pair() {
        let volumes = capacities(vec![PathBuf::from(r"C:\"), PathBuf::from(r"D:\")]).unwrap();
        assert_eq!(volumes.len(), 2);
        for v in volumes {
            println!("quota {} {} {}", v.drive, v.total.unwrap(), v.free.unwrap());
        }
    }
    #[test]
    fn absence_never_claims_an_installed_version() {
        for t in ALL {
            let f = describe(t, None);
            assert!(f.version.is_none());
            assert_eq!(
                f.status,
                if matches!(t, Tool::Claude | Tool::Gemini | Tool::OpenCode) {
                    "unsupported"
                } else {
                    "unverified"
                }
            );
        }
    }
    #[test]
    #[ignore = "requires reviewed local Windows installations"]
    fn inspect_real_packages_without_launching() {
        for t in [Tool::Codex, Tool::Dsh, Tool::Agy, Tool::Grok] {
            let p = Package::verify(t).expect("installation unavailable");
            let f = describe(t, Some(&p));
            assert_eq!(f.status, "verified");
            assert!(f.version.is_some());
            println!("{} {:?} {} pins", f.tool, f.version, p.pinned_files());
        }
    }
}

#[tauri::command]
pub async fn agy_usage(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
) -> Result<serde_json::Value, ()> {
    let desktop = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let active = || {
            crate::product_enabled()
                && window.label() == "main"
                && window.is_visible().unwrap_or(false)
                && desktop.job.lock().is_ok_and(|j| !j.quitting && !j.paused)
        };
        wumode_core::tools::harness::usage::antigravity(active).map_err(|_| ())
    })
    .await
    .map_err(|_| ())?
}
