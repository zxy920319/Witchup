use super::*;
use witchup_core::cleanup::{self as api, Candidate, Preview};
#[derive(Default)]
pub struct Session {
    number: u64,
    preview: Option<Preview>,
}
#[derive(Serialize)]
pub struct List {
    number: u64,
    rows: Vec<Candidate>,
}
fn check(w: &tauri::WebviewWindow, d: &Desktop) -> bool {
    if !cfg!(debug_assertions) || w.label() != "main" || !w.is_visible().unwrap_or(false) {
        return false;
    }
    let j = d.job.lock().unwrap();
    !j.quitting && !j.paused && j.grant.is_none() && j.copy_stop.is_none() && !j.delegated()
}
fn image() -> Result<Image, String> {
    Ok(Image {
        path: std::env::current_exe()
            .map_err(|_| "missing host")?
            .with_file_name("witchup-file-worker.exe"),
        digest: PIN.ok_or("missing worker")?,
    })
}
fn confirm_deletion(window: &tauri::WebviewWindow, message: &str) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    // Keep No focused. Refuse ambiguous, truncated or bidirectional labels.
    if message.encode_utf16().count() > 1800
        || message
            .chars()
            .any(|c| matches!(c,'\0'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
    {
        return false;
    }
    let Ok(owner) = window.hwnd() else {
        return false;
    };
    let text = message.encode_utf16().chain([0]).collect::<Vec<_>>();
    unsafe {
        MessageBoxW(
            owner.0,
            text.as_ptr(),
            windows_sys::w!("确认永久清除 · 无法撤销"),
            MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
        ) == IDYES
    }
}
fn confirm(message: String) -> bool {
    rfd::MessageDialog::new()
        .set_title("核对本机文件操作")
        .set_description(message)
        .set_buttons(rfd::MessageButtons::OkCancel)
        .show()
        == rfd::MessageDialogResult::Ok
}
#[tauri::command]
pub fn cleanup_records(
    state: State<Arc<Desktop>>,
    window: tauri::WebviewWindow,
) -> Result<api::Records, String> {
    if window.label() != "main" || !window.is_visible().unwrap_or(false) {
        return Err("hidden".into());
    }
    api::records(&state.dir).map_err(|_| "unavailable".into())
}
#[tauri::command]
pub async fn cleanup_probe(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    id: i64,
) -> Result<Option<bool>, String> {
    let d = state.inner().clone();
    if !check(&window, &d) {
        return Err("busy".into());
    }
    let Some(f) = rfd::AsyncFileDialog::new()
        .set_title("选择原扫描根目录核对隔离位置")
        .pick_folder()
        .await
    else {
        return Ok(None);
    };
    tauri::async_runtime::spawn_blocking(move || {
        let _lock = d.cleanup.try_lock().map_err(|_| "busy")?;
        if !check(&window, &d) {
            return Err("busy".into());
        }
        api::present(&d.dir, f.path(), id)
            .map(Some)
            .map_err(|_| "unavailable".into())
    })
    .await
    .map_err(|_| "interrupted")?
}
#[tauri::command]
pub async fn cleanup_pick(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    action: String,
    id: i64,
) -> Result<Option<List>, String> {
    let d = state.inner().clone();
    if !check(&window, &d) {
        return Err("busy".into());
    }
    let title = match action.as_str() {
        "preview" => "选择最近一次内容扫描的根目录",
        "restore" | "purge" | "expire" => "重新选择隔离时的扫描根目录",
        "protect" => "选择需要保护的目录",
        "exclude" => "选择要排除的目录",
        "allow" => "选择清理白名单目录",
        "remove" => "",
        _ => return Err("invalid".into()),
    };
    let path = if title.is_empty() {
        PathBuf::new()
    } else {
        let Some(f) = rfd::AsyncFileDialog::new()
            .set_title(title)
            .pick_folder()
            .await
        else {
            return Ok(None);
        };
        f.path().to_owned()
    };
    tauri::async_runtime::spawn_blocking(move || {
        let mut s = d.cleanup.try_lock().map_err(|_| "busy")?;
        if !check(&window, &d) {
            return Err("busy".to_owned());
        }
        s.preview = None;
        if action == "preview" {
            let preview = Preview::inspect(&d.dir, &path, id).map_err(|_| "invalid root")?;
            s.number += 1;
            let list = List {
                number: s.number,
                rows: preview.rows.clone(),
            };
            s.preview = Some(preview);
            return Ok(Some(list));
        }
        if matches!(action.as_str(),"purge"|"expire"){
            let (mode,reason)=if action=="expire"{(api::Mode::Expired,"已隔离至少 30 天")}else{(api::Mode::Held,"手动选择")};
            let ticket=api::Disposal::review(&d.dir,&path,id,mode).map_err(|_|"invalid hold")?;
            let msg=format!("{} · 隔离编号 #{}\n原目录：{}\n文件：{}\n大小：{} 字节\n\n永久清除此隔离文件？文件不会进入回收站，无法恢复。",reason,id,path.display(),ticket.name(),ticket.bytes());
            if !confirm_deletion(&window,&msg) || !check(&window,&d){
                ticket.cancel().map_err(|_|"audit")?;
                return Ok(None)
            }
            ticket.confirmed(&image()?,||check(&window,&d)).map_err(|_|"not confirmed")?;
            return Ok(Some(List{number:s.number,rows:vec![]}))
        }
        let records = api::records(&d.dir).map_err(|_| "unavailable")?;
        let prompt = match action.as_str() {
            "remove" => format!(
                "移除目录规则？\n{}",
                records
                    .rules
                    .iter()
                    .find(|r| r.id == id)
                    .ok_or("missing")?
                    .path
            ),
            "restore" => format!(
                "恢复到以下目录中的原位置？同名文件不会被覆盖。\n{}\n{}",
                path.display(),
                records
                    .holds
                    .iter()
                    .find(|r| r.id == id)
                    .ok_or("missing")?
                    .relative
            ),
            _ => format!("{}，将更新该目录原有规则。\n{}", title, path.display()),
        };
        if !confirm(prompt) || !check(&window, &d) {
            if action == "restore" {
                api::cancel_restore(&d.dir, id).map_err(|_| "audit")?;
            }
            return Ok(None);
        }
        let result = match action.as_str() {
            "remove" => api::remove(&d.dir, id),
            "restore" => api::restore(&d.dir, &path, id, &image()?),
            _ => api::add(&d.dir, &path, &action),
        };
        result.map_err(|_| "rejected")?;
        Ok(Some(List {
            number: s.number,
            rows: vec![],
        }))
    })
    .await
    .map_err(|_| "interrupted")?
}
#[tauri::command]
pub async fn cleanup_hold(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    number: u64,
    entries: Vec<i64>,
    permanent: Option<bool>,
) -> Result<Option<Vec<i64>>, String> {
    let d = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mut s = d.cleanup.try_lock().map_err(|_| "busy")?;
        if !check(&window, &d) || number != s.number || entries.is_empty() || entries.len() > 20 {
            return Err("invalid preview".to_owned());
        }
        let preview = s.preview.take().ok_or("expired")?;
        let rows: Vec<_> = preview
            .rows
            .iter()
            .filter(|r| entries.contains(&r.entry))
            .collect();
        let permanent=permanent==Some(true);
        if rows.len() != entries.len() || (permanent && rows.iter().any(|r|r.kind!="low")) {
            return Err("changed".into());
        }
        let files = rows
            .iter()
            .map(|r| r.relative.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let msg = format!(
            "将 {} 个文件移至同卷隔离区，可按原路径恢复。共 {} 字节。\n{}",
            rows.len(),
            rows.iter().map(|r| r.bytes).sum::<u64>(),
            files
        );
        let confirmed=if permanent {
            let warning=format!("永久清除选中的 {} 个低风险文件？\n根目录：{}\n{}\n\n共 {} 字节。将先隔离再核验清除，不进入回收站，无法撤销。",rows.len(),preview.root().display(),files,rows.iter().map(|r|r.bytes).sum::<u64>());
            confirm_deletion(&window,&warning)
        }else{confirm(msg)};
        if !confirmed {
            for r in rows {
                preview.cancel(&d.dir, r).map_err(|_| "audit")?;
            }
            return Ok(None);
        }
        let worker = image()?;
        let mut failed = Vec::new();
        for r in rows {
            if !check(&window, &d) {
                preview.cancel(&d.dir, r).map_err(|_| "audit")?;
                failed.push(r.entry)
            } else {
                let result=preview.apply(&d.dir,&worker,r).and_then(|id|{
                    if permanent {
                        api::Disposal::review(&d.dir,preview.root(),id,api::Mode::LowRisk)?
                            .confirmed(&worker,||check(&window,&d))?;
                    }
                    Ok(())
                });
                if result.is_err(){failed.push(r.entry)}
            }
        }
        Ok(Some(failed))
    })
    .await
    .map_err(|_| "interrupted")?
}
#[tauri::command]
pub fn cleanup_discard(state: State<Arc<Desktop>>, number: u64) {
    if let Ok(mut session) = state.cleanup.try_lock()
        && session.number == number
    {
        session.preview = None
    }
}
#[tauri::command]
pub async fn completed_estimate(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
) -> Result<Option<witchup_core::review::Estimate>, String> {
    let d = state.inner().clone();
    if !check(&window, &d) {
        return Err("busy".into());
    }
    let Some(root) = rfd::AsyncFileDialog::new()
        .set_title("选择已完工的单个 Git 工作树根目录")
        .pick_folder()
        .await
    else {
        return Ok(None);
    };
    tauri::async_runtime::spawn_blocking(move||{
        let _lock=d.cleanup.try_lock().map_err(|_|"busy")?;
        if !check(&window,&d) {return Err("busy".to_owned())}
        let selected=root.path();
        if !confirm(format!("确认此工作已结束，且仅检查该目录中的共享占用并统计文件大小、依赖和缓存？\n{}\n不会读取会话记录或清理文件。",selected.display())) {return Ok(None)}
        let scope=witchup_core::review::Selection::finished(selected,true).map_err(|_|"invalid selection")?;
        scope.estimate(&d.dir,||check(&window,&d)).map(Some).map_err(|_|"unavailable".into())
    }).await.map_err(|_|"interrupted")?
}
#[tauri::command]
pub async fn completed_dependencies(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    tool: String,
    restore: bool,
) -> Result<Option<u64>, String> {
    let d = state.inner().clone();
    let folder = match tool.as_str() {
        "pnpm" => "node_modules",
        "uv" => ".venv",
        _ => return Err("unknown".into()),
    };
    if !check(&window, &d) {
        return Err("busy".into());
    }
    tauri::async_runtime::spawn_blocking(move||{
        use witchup_core::review::Selection;
        let _lock=d.cleanup.try_lock().map_err(|_|"busy")?;
        let live=||check(&window,&d);
        if !live(){return Err("busy".to_owned())}
        let Some(root)=rfd::FileDialog::new().set_title("选择已完工的工作树根目录").pick_folder() else{return Ok(None)};
        let action=if restore{"恢复"}else{"暂存"};
        let held=format!(".witchup-held-{tool}/payload");
        let (src,dst)=if restore{(held.as_str(),folder)}else{(folder,held.as_str())};
        if !live() || !confirm(format!("确认该工作已结束，允许检查文件占用、Git 标记与锁，并用隔离进程校验依赖、清单、HEAD 和索引？\n{}\n预览{action} {src}，暂不移动。",root.display())) {return Ok(None)}
        let scope=Selection::finished(&root,true).map_err(|_|"scope")?;
        let repo=if std::fs::symlink_metadata(root.join(".git")).is_ok_and(|m|m.is_file()){
            let Some(main)=rfd::FileDialog::new().set_title("选择对应主仓库，核对 Git 登记、分支与锁").pick_folder() else{return Ok(None)};
            Selection::finished(&main,true).map_err(|_|"repository")?
        }else{Selection::finished(&root,true).map_err(|_|"repository")?};
        let image=image()?;
        let plan=scope.dependencies(&repo,&d.dir,&image,&tool,restore,&live).map_err(|_|"unavailable")?;
        let (files,bytes)=plan.totals();
        if !live() || !confirm(format!("确认{action}以下依赖目录？\n{}\n{src} → {dst}\n{files} 个文件，共 {bytes} 字节。在原目录下使用带 .gitignore 的暂存目录，释放空间为 0。不会安装依赖或覆盖文件。",root.display())) {return Ok(None)}
        plan.apply(&live).map_err(|_|"recheck")?;
        Ok(Some(bytes))
    }).await.map_err(|_|"interrupted")?
}
