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
    !j.quitting
        && !j.paused
        && !j.draining()
        && j.grant.is_none()
        && j.copy_stop.is_none()
        && !j.delegated()
}
fn image() -> Result<Image, String> {
    Ok(Image {
        path: std::env::current_exe()
            .map_err(|_| "missing host")?
            .with_file_name("witchup-file-worker.exe"),
        digest: PIN.ok_or("missing worker")?,
    })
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
        "restore" => "重新选择隔离时的扫描根目录",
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
        if rows.len() != entries.len() {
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
        if !confirm(msg) {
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
            } else if preview.apply(&d.dir, &worker, r).is_err() {
                failed.push(r.entry)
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
