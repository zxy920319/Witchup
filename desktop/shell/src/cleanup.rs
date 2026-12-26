#[path = "batch.rs"]
pub mod batch;
#[path = "checkout_removal.rs"]
pub mod removal;
#[path = "cleanup_space.rs"]
mod cleanup_space;
use cleanup_space::{Outcome, Space};
use super::*;
use wumode_core::cleanup::{self as api, Candidate, Preview};
#[derive(Default)]
pub struct Session {
    number: u64,
    preview: Option<Preview>,
    temp_generation: u64,
    batch: Option<batch::Batch>,
    revision: u64,
}
#[derive(Serialize)]
pub struct List {
    free_delta: Option<i64>,
    number: u64,
    rows: Vec<Candidate>,
}
#[derive(Serialize)]
pub struct QuickReport {
    files: Option<List>,
    page: Option<api::TempPage>,
    caches: Vec<(&'static str, Option<wumode_core::cache::Preview>, bool)>,
}
#[tauri::command]
pub async fn quick_inventory(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    files: bool,
    tools: bool,
    resume: Option<u64>,
) -> Result<Option<QuickReport>, ()> {
    use wumode_core::cache::{self, Kind};
    let d = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _lock = d.candidates.try_lock().map_err(|_| ())?;
        let mut s = d.cleanup.try_lock().map_err(|_| ())?;
        let generation = d.app_generation.load(std::sync::atomic::Ordering::Acquire);
        let live = || {
            generation == d.app_generation.load(std::sync::atomic::Ordering::Acquire)
                && check(&window, &d)
        };
        if !live() || !(files || tools) {
            return Err(());
        }
        let mut report = QuickReport {
            files: None,
            page: None,
            caches: vec![],
        };
        if let Some(number) = resume {
            if !files || tools || number != s.number || s.temp_generation != generation {
                return Err(());
            }
        } else {
            s.preview = None;
        }
        if tools {
            for (name, kind) in [
                ("uv", Kind::Uv),
                ("pip", Kind::Pip),
                ("npm", Kind::Npm),
                ("pnpm", Kind::Pnpm),
            ] {
                if !live() {
                    return Err(());
                }
                let p = cache::estimate(kind, live).ok();
                report
                    .caches
                    .push((name, p, api::cache_permitted(&d.dir, kind).unwrap_or(false)));
            }
        }
        if files {
            if resume.is_none() {
                s.number += 1;
                s.temp_generation = generation;
                s.preview = Preview::temporary(&d.dir).ok();
            }
            let number = s.number;
            if let Some(mut preview) = s.preview.take() {
                let from = preview.rows.len();
                report.page = Some(preview.next_temp(&d.dir, live).map_err(|_| ())?);
                report.files = Some(List { free_delta: None,
                    number,
                    rows: preview.rows[from..].to_vec(),
                });
                s.preview = Some(preview);
            } else if resume.is_some() {
                return Err(());
            }
        }
        if !live() {
            s.preview = None;
            return Err(());
        }
        Ok(Some(report))
    })
    .await
    .map_err(|_| ())?
}
pub(super) fn check(w: &tauri::WebviewWindow, d: &Desktop) -> bool {
    if !crate::product_enabled() || w.label() != "main" || !w.is_visible().unwrap_or(false) {
        return false;
    }
    let j = d.job.lock().unwrap();
    !j.quitting
        && !j.paused
        && !j.draining()
        && j.grant.is_none()
        && !j.delegated()
}
fn image() -> Result<Image, String> {
    worker_image().map_err(|_| "unverified worker".to_owned())
}
fn confirm_deletion(window: &tauri::WebviewWindow, message: &str) -> bool {
    confirm_action(window, message, "确认永久清除 · 无法撤销")
}
pub(super) fn confirm_action(
    window: &tauri::WebviewWindow,
    message: &str,
    title: &str,
) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    let original = message;
    let message = crate::language::text(original);
    let title: Vec<_> = crate::language::text(title).encode_utf16().chain([0]).collect();
    // Keep No focused. Refuse ambiguous, truncated or bidirectional labels.
    if [original, message.as_str()].iter().any(|message| message.encode_utf16().count() > 1800
        || message
            .chars()
            .any(|c| matches!(c,'\0'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')))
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
            title.as_ptr(),
            MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
        ) == IDYES
    }
}
fn confirm(window: &tauri::WebviewWindow, message: String) -> bool {
    rfd::MessageDialog::new().set_parent(window)
        .set_title(crate::language::text("核对本机文件操作"))
        .set_description(crate::language::text(message))
        .set_buttons(rfd::MessageButtons::OkCancel)
        .show()
        == rfd::MessageDialogResult::Ok
}
#[tauri::command]
pub fn cleanup_operation(
    state: State<Arc<Desktop>>,
    window: tauri::WebviewWindow,
    id: i64,
) -> Result<api::Operation, String> {
    if window.label() != "main" || !window.is_visible().unwrap_or(false) {
        return Err("hidden".into());
    }
    api::operation(&state.dir, id).map_err(|_| "unavailable".into())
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
    let Some(f) = rfd::AsyncFileDialog::new().set_parent(&window)
        .set_title(crate::language::text("选择原扫描根目录核对隔离位置"))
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
        "restore" | "purge" | "expire" | "recover_weight" => "重新选择隔离时的扫描根目录",
        "protect" => "选择需要保护的目录",
        "exclude" => "选择要排除的目录",
        "allow" => "选择清理白名单目录",
        "remove" => "",
        _ => return Err("invalid".into()),
    };
    let path = if title.is_empty() {
        PathBuf::new()
    } else {
        let Some(f) = rfd::AsyncFileDialog::new().set_parent(&window)
            .set_title(crate::language::text(title))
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
            let list = List { free_delta: None,
                number: s.number,
                rows: preview.rows.clone(),
            };
            s.preview = Some(preview);
            return Ok(Some(list));
        }
        if action=="recover_weight"{
            let done=api::weight::recovery::recover(&d.dir,&path,id,&image()?,|msg|check(&window,&d)&&confirm_action(&window,msg,"确认模型下载与恢复"),&||check(&window,&d)).map_err(|_|"unconfirmed")?;
            return Ok(done.then_some(List{ free_delta: None,number:s.number,rows:vec![]}))
        }
        if matches!(action.as_str(),"purge"|"expire"){
            let (mode,reason)=if action=="expire"{(api::Mode::Expired,"已隔离至少 30 天")}else{(api::Mode::Held,"手动选择")};
            let ticket=api::Disposal::review(&d.dir,&path,id,mode).map_err(|_|"invalid hold")?;
            let msg=format!("{} · 隔离编号 #{}\n原目录：{}\n文件：{}\n大小：{} 字节\n\n永久清除此隔离文件？文件不会进入回收站，无法撤销。即使已登记来源，也不保证能重新下载。",reason,id,path.display(),ticket.name(),ticket.bytes());
            if !confirm_deletion(&window,&msg) || !check(&window,&d){
                ticket.cancel().map_err(|_|"audit")?;
                return Ok(None)
            }
            let space=Space::start([path.as_path()]);
            ticket.confirmed(&image()?,||check(&window,&d)).map_err(|_|"not confirmed")?;
            return Ok(Some(List{free_delta:space.and_then(Space::delta),number:s.number,rows:vec![]}))
        }
        let records = api::records(&d.dir).map_err(|_| "unavailable")?;
        let prompt = match action.as_str() {
            "remove" => format!(
                "移除该规则或文件偏好？\n{}",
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
        if !confirm(&window, prompt) || !check(&window, &d) {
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
        Ok(Some(List { free_delta: None,
            number: s.number,
            rows: vec![],
        }))
    })
    .await
    .map_err(|_| "interrupted")?
}
#[tauri::command]
pub async fn file_preference(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    id: i64,
    entry: i64,
    choice: String,
) -> Result<bool, ()> {
    let d = state.inner().clone();
    if !check(&window, &d) {
        return Err(());
    }
    let Some(folder) = rfd::AsyncFileDialog::new().set_parent(&window)
        .set_title(crate::language::text("选择原扫描根目录以核对文件身份"))
        .pick_folder()
        .await
    else {
        return Ok(false);
    };
    tauri::async_runtime::spawn_blocking(move||{
 let mut session=d.cleanup.try_lock().map_err(|_|())?;
 if !check(&window,&d){return Err(())}
 let changed=api::prefer(&d.dir,folder.path(),id,entry,&choice,|label,path|{
 check(&window,&d)&&confirm_action(&window,&format!("为以下路径设置「{label}」？生效期间不列入清理预览。可在清理规则中撤销。\n{}",path.display()),"确认文件偏好")&&check(&window,&d)
 }).map_err(|_|())?;
 if changed{session.preview=None}
 Ok(changed)
 }).await.map_err(|_|())?
}
fn file_summary(preview: &Preview, rows: &[&Candidate]) -> String {
    let bytes = rows.iter().map(|r| r.bytes as u128).sum::<u128>();
    let mut msg = format!(
        "已选 {} 个文件，共 {:.2} MiB（{} 字节）\n目录：{}",
        rows.len(),
        bytes as f64 / 1048576.0,
        bytes,
        preview.root().display()
    );
    let mut shown = 0;
    for row in rows.iter().take(5) {
        if row.relative.encode_utf16().count() > 120 {
            break;
        }
        msg.push('\n');
        msg.push_str(&row.relative);
        shown += 1;
    }
    if rows.len() > shown {
        msg.push_str(&format!(
            "\n另有 {} 个已选文件，完整清单见清理预览。",
            rows.len() - shown
        ))
    }
    msg
}
type FileProgress = Option<tauri::ipc::Channel<(usize, usize)>>;
fn file_progress(progress: &FileProgress, done: usize, total: usize) {
    if let Some(channel) = progress
        && (done % 10 == 0 || done == total)
    {
        let _ = channel.send((done, total));
    }
}
#[tauri::command]
pub async fn cleanup_hold(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    number: u64,
    entries: Vec<i64>,
    permanent: Option<bool>,
    progress: Option<tauri::ipc::JavaScriptChannelId>,
) -> Result<Option<Outcome<i64>>, String> {
    let progress: FileProgress = progress.map(|id| id.channel_on(window.as_ref().clone()));
    let d = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mut s = d.cleanup.try_lock().map_err(|_| "busy")?;
        if !check(&window, &d) || number != s.number || entries.is_empty() {
            return Err("invalid preview".to_owned());
        }
        let preview = s.preview.take().ok_or("expired")?;
        let permanent=permanent==Some(true);
        let rows=preview.selected_files(&entries,permanent).ok_or("changed")?;
        let summary=file_summary(&preview,&rows);
        let confirmed=if permanent {
            confirm_deletion(&window,&format!("{summary}\n\n永久清除所选低风险文件，不进入回收站。请确认所选内容可以安全删除，删除后将无法恢复。"))
        }else{confirm(&window, format!("{summary}\n\n核对后将所选文件移至同卷隔离区，可恢复，不释放空间。"))};
        if !confirmed {
            for r in rows {
                preview.cancel(&d.dir, r).map_err(|_| "audit")?;
            }
            return Ok(None);
        }
        let confirmed_at=std::time::Instant::now();
        let worker = image()?;
        let mut failed = Vec::new();
        let total=rows.len();
        let mut skipped=0;
        let space=if permanent{Space::start([preview.root()])}else{None};
        for (index,r) in rows.into_iter().enumerate() {
            file_progress(&progress,index,total);
            if !check(&window, &d) {
                preview.cancel(&d.dir, r).map_err(|_| "audit")?;
                skipped+=1;
                failed.push(r.entry)
            } else {
                let result=preview.apply_batch(&d.dir,&worker,r,confirmed_at).and_then(|id|{
                    if permanent {
                        api::Disposal::review(&d.dir,preview.root(),id,api::Mode::LowRisk)?
                            .confirmed(&worker,||check(&window,&d))?;
                    }
                    Ok(())
                });
                if result.is_err(){failed.push(r.entry)}
            }
        }
        file_progress(&progress,total,total);
        Ok(Some(Outcome{items:failed,skipped,free_delta:space.and_then(Space::delta)}))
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
) -> Result<Option<wumode_core::review::Estimate>, String> {
    let d = state.inner().clone();
    if !check(&window, &d) {
        return Err("busy".into());
    }
    let Some(root) = rfd::AsyncFileDialog::new().set_parent(&window)
        .set_title(crate::language::text("选择已完工的单个 Git 工作树根目录"))
        .pick_folder()
        .await
    else {
        return Ok(None);
    };
    tauri::async_runtime::spawn_blocking(move||{
        let _lock=d.cleanup.try_lock().map_err(|_|"busy")?;
        if !check(&window,&d) {return Err("busy".to_owned())}
        let selected=root.path();
        if !confirm(&window, format!("确认此工作已结束，检查该目录中的共享占用、文件大小、依赖和缓存，以及当前账户默认安装位置的 pnpm 和 uv 文件是否存在（不运行工具），并在本机显示最多 50 个满 7 天且有对应源码的字节码相对路径？\n{}\n不会读取会话记录或清理文件。",selected.display())) {return Ok(None)}
        let scope=wumode_core::review::Selection::finished(selected,true).map_err(|_|"invalid selection")?;
        let mut result=scope.estimate(&d.dir,||check(&window,&d)).map_err(|_|"unavailable".to_owned())?;
        result.check_default_tools().map_err(|_|"unavailable".to_owned())?;
        if !check(&window,&d){return Err("busy".to_owned())}
        Ok(Some(result))
    }).await.map_err(|_|"interrupted")?
}
#[tauri::command]
pub async fn checkout_status(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
) -> Result<Option<&'static str>, String> {
    let d = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || inspect_checkout(&d, &window))
        .await
        .map_err(|_| "interrupted")?
}
fn inspect_checkout(
    d: &Desktop,
    window: &tauri::WebviewWindow,
) -> Result<Option<&'static str>, String> {
    use wumode_core::review::Selection;
    let _lock = d.cleanup.try_lock().map_err(|_| "busy")?;
    let live = || check(window, d);
    if !live() {
        return Err("busy".to_owned());
    }
    let Some(root) = rfd::FileDialog::new().set_parent(window)
        .set_title(crate::language::text("选择已完工的工作树"))
        .pick_folder()
    else {
        return Ok(None);
    };
    if !live() {
        return Ok(None);
    }
    let Some(main) = rfd::FileDialog::new().set_parent(window)
        .set_title(crate::language::text("选择对应主仓库，检查主仓库时请重复选择"))
        .pick_folder()
    else {
        return Ok(None);
    };
    if [&root, &main]
        .iter()
        .any(|p| p.to_str().is_none_or(|s| s.chars().any(char::is_control)))
    {
        return Err("invalid path".to_owned());
    }
    let question = format!(
        "确认任务已完工，允许只读检查本地 Git 登记、提交、索引、工作区文件摘要和占用？\n工作树 {}\n主仓库 {}\n不联网，不执行 Git，不登记或回收目录。",
        root.display(),
        main.display()
    );
    if !live()
        || !confirm_action(window, &question, "工作树状态 · 只读")
        || !live()
    {
        return Ok(None);
    }
    let tree = Selection::finished(&root, true).map_err(|_| "scope")?;
    let repo = Selection::finished(&main, true).map_err(|_| "repository")?;
    let result = tree
        .checkout_status(&repo, &d.dir, &image()?, live)
        .map_err(|_| "unknown")?;
    if !live() {
        return Err("revoked".into());
    }
    Ok(Some(result))
}
#[tauri::command]
pub async fn local_delivery(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
) -> Result<Option<wumode_core::review::LocalDelivery>, String> {
    let d = state.inner().clone();
    if !check(&window, &d) {
        return Err("busy".into());
    }
    tauri::async_runtime::spawn_blocking(move ||{
        use wumode_core::review::Selection;
        let _lock=d.cleanup.try_lock().map_err(|_|"busy")?;
        let live=||check(&window,&d);
        if !live(){return Err("busy".to_owned())}
        let Some(root)=rfd::FileDialog::new().set_parent(&window).set_title(crate::language::text("选择已完工的附加工作树")).pick_folder() else{return Ok(None)};
        let Some(main)=rfd::FileDialog::new().set_parent(&window).set_title(crate::language::text("选择主仓库，以当前检出的分支为目标")).pick_folder() else{return Ok(None)};
        let question=format!("只读检查本地 Git 登记、分支及提交对象？\n完工工作树 {}\n目标仓库 {}\n不联网，不执行 Git 或仓库脚本。",root.display(),main.display());
        if !live() || !confirm(&window, question){return Ok(None)}
        let scope=Selection::finished(&root,true).map_err(|_|"scope")?;
        let repo=Selection::finished(&main,true).map_err(|_|"repository")?;
        let result=scope.local_delivery(&repo,&d.dir,live).map_err(|_|"unknown")?;
        if !live(){return Err("revoked".into())}
        Ok(Some(result))
    }).await.map_err(|_|"interrupted")?
}
#[derive(Serialize)]
#[serde(untagged)]
pub enum DependencyResult {
    Preview {
        included: Option<bool>,
        files: u64,
        bytes: u64,
        shared: u64,
    },
    Bytes(u64),
    Space(wumode_core::review::SpaceChange),
}
#[tauri::command]
pub async fn completed_dependencies(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    tool: String,
    restore: bool,
    shared: Option<bool>,
    compress: Option<bool>,
    preview: Option<bool>,
) -> Result<Option<DependencyResult>, String> {
    let d = state.inner().clone();
    let folder = match tool.as_str() {
        "pnpm" => "node_modules",
        "uv" => ".venv",
        _ => return Err("unknown".into()),
    };
    let preview = preview.unwrap_or(false);
    if !check(&window, &d) || (compress.is_some() && !restore) || (preview && restore) {
        return Err("busy".into());
    }
    tauri::async_runtime::spawn_blocking(move || {
        use wumode_core::review::Selection;
        let _lock=d.cleanup.try_lock().map_err(|_|"busy")?;
        let live=||check(&window,&d);
        if !live(){return Err("busy".to_owned())}
        let Some(root)=rfd::FileDialog::new().set_parent(&window).set_title(crate::language::text("选择已完工的工作树根目录")).pick_folder() else{return Ok(None)};
        let action=match compress{
            Some(true)=>"压缩", Some(false)=>"解压",None if preview=>"本地提交关系与依赖可恢复条件（仅限附加工作树，不作任何修改）",None if restore=>"恢复",None=>"暂存"
        };
        let held=format!(".wumode-held-{tool}/payload");
        let (src,dst)=if restore{(held.as_str(),folder)}else{(folder,held.as_str())};
        let intro=format!("确认该工作已结束，允许检查文件占用、Git 标记、跟踪状态和锁，并用隔离进程校验依赖、清单、HEAD 和索引？\n{}\n预览{action} {src}，暂不移动。",root.display());
        if !live() || !confirm(&window, intro) {return Ok(None)}
        let mut scope=Selection::finished(&root,true).map_err(|_|"scope")?;
        let repo=if std::fs::symlink_metadata(root.join(".git")).is_ok_and(|m|m.is_file()){
            let Some(main)=rfd::FileDialog::new().set_parent(&window).set_title(crate::language::text("选择对应主仓库，核对 Git 登记、分支与锁")).pick_folder() else{return Ok(None)};
            Selection::finished(&main,true).map_err(|_|"repository")?
        }else{Selection::finished(&root,true).map_err(|_|"repository")?};
        if shared==Some(true){
            let Some(cache)=rfd::FileDialog::new().set_parent(&window).set_title(crate::language::text("仅选择对应的包缓存目录")).pick_folder() else{return Ok(None)};
            let question=format!("允许枚举此目录内的文件标识，核对只有两处链接的共享依赖？\n{}\n不会修改缓存。",cache.display());
            if !live() || !confirm(&window, question){return Ok(None)}
            scope=scope.with_dependency_store(&cache).map_err(|_|"store")?;
        }
        let image=image()?;
        let plan=scope.dependencies(&repo,&d.dir,&image,&tool,restore,&live).map_err(|_|"unavailable")?;
        if preview {
            let included=plan.preview_delivery(&live).map_err(|_|"unconfirmed")?;
            let (files,bytes)=plan.totals();
            return Ok(Some(DependencyResult::Preview{included,files,bytes,shared:plan.shared()}))
        }
        if let Some(mode)=compress{
            let (key,bytes)=plan.compression_candidate(mode).ok_or("no_candidate")?;
            let file=root.join(&held).join(key.strip_prefix(folder).map_err(|_|"path")?);
            let question=format!("确认对以下单个独立暂存文件执行 NTFS {action}？\n{}\n逻辑大小 {bytes} 字节。解压需要可用空间。不会删除文件或修改共享缓存。",file.display());
            if !live() || !confirm(&window, question){return Ok(None)}
            let result=plan.change_compression(mode,&live).map_err(|_|"recheck")?;
            return Ok(Some(DependencyResult::Space(result)))
        }
        let (files,bytes)=plan.totals();
        let count=plan.shared();
        let question=format!("确认{action}以下依赖目录？\n{}\n{src} → {dst}\n{files} 个文件，共 {bytes} 字节，其中 {count} 个共享文件。在原目录下使用带 .gitignore 的暂存目录，释放空间为 0。不会安装依赖或覆盖文件。",root.display());
        if !live() || !confirm(&window, question){return Ok(None)}
        plan.apply(&live).map_err(|_|"recheck")?;
        Ok(Some(DependencyResult::Bytes(bytes)))
    }).await.map_err(|_|"interrupted")?
}

include!(concat!(env!("OUT_DIR"), "/github_cli.rs"));
fn confirmed_read<T>(
    live: impl Fn() -> bool,
    consent: impl FnOnce() -> bool,
    read: impl FnOnce() -> Result<T, String>,
) -> Result<Option<T>, String> {
    if !live() || !consent() || !live() {
        return Ok(None);
    }
    let result = read()?;
    if !live() {
        return Err("revoked".into());
    }
    Ok(Some(result))
}

#[test]
fn remote_reads_require_current_consent() {
    use std::cell::Cell;
    let active = Cell::new(true);
    let count = Cell::new(0);
    let read = || {
        count.set(count.get() + 1);
        Ok("observed")
    };
    let live = || active.get();
    assert_eq!(confirmed_read(live, || false, read), Ok(None));
    assert_eq!(
        confirmed_read(
            live,
            || {
                active.set(false);
                true
            },
            read
        ),
        Ok(None)
    );
    assert_eq!(confirmed_read(live, || panic!("inactive"), read), Ok(None));
    assert_eq!(count.get(), 0);
    active.set(true);
    assert_eq!(confirmed_read(live, || true, read), Ok(Some("observed")));
    assert_eq!(count.get(), 1);
    assert_eq!(
        confirmed_read(
            live,
            || true,
            || {
                active.set(false);
                read()
            }
        ),
        Err("revoked".into())
    );
}

#[tauri::command]
pub async fn remote_delivery(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    url: String,
    ticket: Option<String>,
) -> Result<Option<wumode_core::review::RemoteEvidence>, String> {
    let d = state.inner().clone();
    if url.len() > 300 || !check(&window, &d) {
        return Err("invalid".into());
    }
    use wumode_core::review::PullRequest;
    tauri::async_runtime::spawn_blocking(move||{
        let _lock=d.cleanup.try_lock().map_err(|_|"busy")?;
        let live=||check(&window,&d);
        let pin=GH_PIN.ok_or("missing")?;
        let url=if url.is_empty(){
            let key=ticket.as_deref().ok_or("invalid")?;
            let project=wumode_core::tools::proposal::evidence_project(key).map_err(|_|"unconfigured")?;
            let Some(found)=confirmed_read(live,||confirm(&window, format!("只读查询项目 {project} 的工单 {key}，查找当前交付对应的唯一 PR？访问 GitHub 前将再次确认。")),
                || PullRequest::current_pull(key,live).map_err(|_|"no_unique_pull".to_owned()))? else{return Ok(None)};
            found.ok_or("historical_delivery")?
        }else{url};
        let request=PullRequest::parse(&url).map_err(|_|"invalid")?;
        let prompt=format!("允许本次使用已安装的 GitHub CLI 联网只读查询以下 PR、来源提交的检查结果及目标分支的提交关系？\n{url}\n同时比对本机工单交付回执，不改变工单状态。不发送本地路径、分支、文件或提交编号。");
        let prompt=if let Some(key)=&ticket{
            let project=wumode_core::tools::proposal::evidence_project(key).map_err(|_|"unconfigured")?;
            format!("允许使用本机 WuMode Client 只读查询项目 {project} 的工单 {key} 交付记录，并联网核对 GitHub PR {url}、检查结果和目标分支？只显示匹配状态，不上传文件或提交完成。")
        }else{prompt};
        confirmed_read(live,||confirm(&window, prompt),||match ticket{
            Some(key)=>request.hub_delivery(pin,&key,live),
            None=>request.delivery(pin,&d.dir,live)
        }.map_err(|_|"unknown".to_string()))
    }).await.map_err(|_|"interrupted")?
}

#[tauri::command]
pub async fn completed_tree(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    restore: bool,
    ticket: String,
    url: String,
) -> Result<Option<(u64, u64)>, String> {
    let d = state.inner().clone();
    if !check(&window, &d) || url.len() > 300 || ticket.len() > 60 {
        return Err("invalid".into());
    }
    tauri::async_runtime::spawn_blocking(move || tree_action(d, window, restore, ticket, url, None))
        .await
        .map_err(|_| "interrupted")?
}
fn tree_action(
    d: Arc<Desktop>,
    window: tauri::WebviewWindow,
    restore: bool,
    ticket: String,
    url: String,
    pair: Option<(PathBuf, PathBuf)>,
) -> Result<Option<(u64, u64)>, String> {
    use wumode_core::review::{PullRequest, Selection, TreeHold};
    let _lock = d.cleanup.try_lock().map_err(|_| "busy")?;
    let live = || check(&window, &d);
    let ask = |message: &str| {
        live()
            && !message.contains(['\r', '\t'])
            && confirm_action(&window, message, "工作树 · 核对单个目录")
            && live()
    };
    if !live() {
        return Err("busy".to_string());
    }
    let local = pair.is_some() && ticket.is_empty();
    let (root, main) = if let Some(paths) = pair {
        paths
    } else {
        let Some(root) = rfd::FileDialog::new().set_parent(&window)
            .set_title(crate::language::text(if restore {
                "选择暂存目录，若中断后仍在原位则选择原目录"
            } else {
                "选择已完工且停止使用的受托工作树"
            }))
            .pick_folder()
        else {
            return Ok(None);
        };
        if !live() {
            return Ok(None);
        }
        let Some(main) = rfd::FileDialog::new().set_parent(&window).set_title(crate::language::text("选择主仓库")).pick_folder() else {
            return Ok(None);
        };
        (root, main)
    };
    let scope = format!("工作树 {}\n主仓库 {}", root.display(), main.display());
    if !ask(&format!(
        "{scope}\n确认任务已完工、目录无人使用，允许本次只读核对登记、提交、索引和工作区内容？"
    )) {
        return Ok(None);
    }
    let selected = Selection::finished(&root, true).map_err(|_| "scope")?;
    let repo = Selection::finished(&main, true).map_err(|_| "scope")?;
    let worker = image()?;
    let request = if restore || local {
        None
    } else {
        let project =
            wumode_core::tools::proposal::evidence_project(&ticket).map_err(|_| "project")?;
        if !ask(&format!(
            "仅查询项目 {project} 的工单 {ticket} 交付证据？不会提交工单。"
        )) {
            return Ok(None);
        }
        let url = if url.is_empty() {
            PullRequest::discover(&ticket, live).map_err(|_| "delivery")?
        } else {
            url
        };
        let pr = PullRequest::parse(&url).map_err(|_| "url")?;
        if !ask(&format!(
            "允许联网只读核对 {url} 的合并与检查结果及工单 {ticket}，确认暂存时再次复核？不会发送本地文件。"
        )) {
            return Ok(None);
        }
        Some(pr)
    };
    let query = || {
        request
            .as_ref()
            .map(|pr| pr.hub_delivery(GH_PIN.ok_or("missing")?, &ticket, live))
            .transpose()
            .map_err(|_| "delivery")
    };
    let evidence = query()?;
    let plan = if local {
        TreeHold::prepare_local(selected, repo, &d.dir, &worker, &live)
    } else {
        TreeHold::prepare(selected, repo, &d.dir, &worker, evidence.as_ref(), &live)
    }
    .map_err(|_| "retain")?;
    let (files, bytes) = plan.totals();
    let action = if restore {
        "恢复原目录并解除本次暂存锁"
    } else {
        "锁定 Git 登记，将整树移至同级暂存目录。恢复前请勿使用该工作树"
    };
    if !ask(&format!(
        "{scope}\n{files} 个文件，共 {bytes} 字节。\n{action}\n目标 {}\n保留分支和所有文件，释放空间为 0。仅处理此目录，确认继续？",
        plan.destination().display()
    )) {
        return Ok(None);
    }
    if let Some(first) = evidence {
        let current = query()?.ok_or("delivery")?;
        if !first.same_delivery(&current) {
            return Err("delivery".into());
        }
    }
    plan.apply(&live).map_err(|_| "interrupted")?;
    Ok(Some((files, bytes)))
}

#[tauri::command]
pub async fn weight_action(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    id: i64,
    entry: i64,
    action: api::weight::Action,
) -> Result<bool, ()> {
    let d = state.inner().clone();
    if !check(&window, &d) {
        return Err(());
    }
    let Some(folder) = rfd::AsyncFileDialog::new().set_parent(&window)
        .set_title(crate::language::text("选择原内容扫描的独立模型目录"))
        .pick_folder()
        .await
    else {
        return Ok(false);
    };
    tauri::async_runtime::spawn_blocking(move || {
        let mut session = d.cleanup.try_lock().map_err(|_| ())?;
        let active = || check(&window, &d);
        if !active() {
            return Err(());
        }
        session.preview = None;
        let worker = image().map_err(|_| ())?;
        let selected = api::weight::Target {
            dir: &d.dir,
            root: folder.path(),
            image: &worker,
            run: id,
            entry,
        };
        selected
            .apply(
                action,
                |msg| active() && confirm_action(&window, msg, "确认独立模型操作"),
                active,
            )
            .map_err(|_| ())
    })
    .await
    .map_err(|_| ())?
}

/// The map can only hand off candidates from this exact selection.
/// Disposal still goes through cleanup_hold and its native confirmation.
#[tauri::command]
pub async fn space_preview(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    id: i64,
    path: String,
    folder: bool,
) -> Result<Option<List>, &'static str> {
    let d = state.inner().clone();
    if !check(&window, &d) || path.is_empty() { return Err("busy"); }
    let Some(root) = rfd::AsyncFileDialog::new().set_parent(&window)
        .set_title(crate::language::text("选择原内容扫描的根目录，核对所选项目"))
        .pick_folder().await else { return Ok(None); };
    tauri::async_runtime::spawn_blocking(move || {
        let mut session = d.cleanup.try_lock().map_err(|_| "busy")?;
        if !check(&window, &d) { return Err("busy"); }
        let preview = Preview::inspect_scope(&d.dir, root.path(), id, Some((&path, folder)))
            .map_err(|_| "scope")?;
        session.number += 1;
        let list = List { free_delta: None, number: session.number, rows: preview.rows.clone() };
        session.preview = Some(preview);
        Ok(Some(list))
    }).await.map_err(|_| "scope")?
}
