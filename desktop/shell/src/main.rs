#![windows_subsystem = "windows"]
use serde::Serialize;
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};
use tauri::{
    AppHandle, Manager, State,
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
};
use witchup_core::monitor::{Local, Reading};
use witchup_core::tools::bridge::Observation;
use witchup_core::{Grant, Image, Item, Summary, history, recover, scan};
include!(concat!(env!("OUT_DIR"), "/worker.rs"));
fn worker_image() -> witchup_core::Result<Image> {
    let path = std::env::current_exe()?.with_file_name("witchup-file-worker.exe");
    let digest = PIN.ok_or("worker unavailable")?;
    match WORKER_CERT {
        Some(cert) => witchup_core::tools::package::signed_worker(&path, digest, cert),
        None if cfg!(debug_assertions) => Ok(Image { path, digest }),
        None => Err("unsigned build".into()),
    }
}
mod activity;
mod applications;
mod choices;
mod cleanup;
mod diagnostics;
mod docker;
mod edits;
mod environment;
mod explain;
mod legacy;
mod local_task;
mod model_review;
mod observe;
mod processes;
mod projects;
mod proposal;
mod reports;
mod resident;
mod service;
#[cfg(feature = "smoke")]
mod smoke;
mod startup;
mod vault;

#[derive(Default)]
struct Job {
    service: witchup_core::service::Service,
    scan_job: service::Ticket,
    patrol: reports::Plan,
    batch: Vec<proposal::batch::Slot>,
    handoff_check: Option<Observation>,
    schedule: Option<witchup_core::tools::proposal::Schedule>,
    pairing: bool,
    binding_event: Option<proposal::BindingEvent>,
    schedule_error: bool,
    copy: vault::CopyState,
    copy_stop: Option<Arc<std::sync::atomic::AtomicBool>>,
    card: Option<proposal::Card>,
    startup_check: Option<Observation>,
    grant: Option<Grant>,
    saved_root: Option<[u8; 16]>,
    pending_roots: Vec<[u8; 16]>,
    model_lists: Vec<([u8; 16], witchup_core::saved::ModelList)>,
    last: Option<Summary>,
    sequence: u64,
    paused: bool,
    quitting: bool,
    failure: bool,
}
struct Desktop {
    observer: observe::Panel,
    editor: edits::Editor,
    local_task: local_task::Scope,
    cleanup: Mutex<cleanup::Session>,
    monitor: Mutex<Local>,
    processes: processes::Session,
    resident: resident::Session,
    docker: docker::Session,
    activity: activity::Tracker,
    explain: explain::Panel,
    app_generation: std::sync::atomic::AtomicU64,
    candidates: Mutex<witchup_core::tools::Registry>,
    dir: PathBuf,
    job: Mutex<Job>,
}
#[tauri::command]
fn start_local(state: State<Arc<Desktop>>, window: tauri::WebviewWindow) -> Option<u64> {
    if window.label() != "main" || !window.is_visible().ok()? {
        return None;
    }
    Some(state.monitor.lock().ok()?.start())
}
#[tauri::command]
fn read_local(
    state: State<Arc<Desktop>>,
    window: tauri::WebviewWindow,
    generation: u64,
) -> Option<Reading> {
    if window.label() != "main" || !window.is_visible().ok()? {
        return None;
    }
    state.monitor.lock().ok()?.read(generation)
}
#[tauri::command]
fn stop_local(state: State<Arc<Desktop>>, generation: u64) {
    if let Ok(mut local) = state.monitor.lock() {
        local.end(generation)
    }
}
#[derive(Serialize)]
struct View {
    capacity_notice: Option<String>,
    remaining_roots: usize,
    model_batch: Option<u64>,
    batch: Vec<proposal::batch::Row>,
    handoff_check: Option<Observation>,
    schedule: Option<witchup_core::tools::proposal::Schedule>,
    pairing: bool,
    binding_event: Option<proposal::BindingEvent>,
    schedule_error: bool,
    copy: vault::CopyState,
    proposal: Option<proposal::Card>,
    startup_check: Option<Observation>,
    busy: bool,
    paused: bool,
    sequence: u64,
    progress: Option<Summary>,
    failure: bool,
    ready: bool,
}

#[tauri::command]
fn snapshot(state: State<Arc<Desktop>>) -> View {
    let job = state.job.lock().unwrap();
    #[cfg(feature = "smoke")]
    if job.startup_check != Some(Observation::Checking) {
        smoke::READY.store(true, std::sync::atomic::Ordering::Release);
    }
    let (batch, sequence) = proposal::batch::snapshot(&job);
    View {
        remaining_roots: job.pending_roots.len(),
        model_batch: (job.grant.is_none() && job.model_lists.len() > 1).then_some(job.scan_job.id),
        capacity_notice: job.patrol.notice.clone(),
        batch,
        proposal: job.card.clone(),
        handoff_check: job.handoff_check,
        schedule: job.schedule.clone(),
        pairing: job.pairing,
        binding_event: job.binding_event,
        schedule_error: job.schedule_error,
        copy: job.copy.clone(),
        startup_check: job.startup_check,
        busy: job.grant.is_some(),
        paused: job.paused,
        progress: job.last.clone(),
        sequence,
        failure: job.failure,
        ready: PIN.is_some() && crate::product_enabled(),
    }
}
#[tauri::command]
async fn scans(state: State<'_, Arc<Desktop>>) -> Result<Vec<Summary>, String> {
    let dir = state.dir.clone();
    tauri::async_runtime::spawn_blocking(move || {
        history(&dir).map_err(|_| "无法读取本机历史".into())
    })
    .await
    .map_err(|_| "历史读取中断")?
}
#[tauri::command]
async fn results(
    state: State<'_, Arc<Desktop>>,
    id: i64,
    filter: String,
    offset: u32,
    models: bool,
    duplicate_min: Option<u64>,
) -> Result<Vec<Item>, String> {
    let dir = state.dir.clone();
    tauri::async_runtime::spawn_blocking(move || {
        witchup_core::history_page(&dir, id, &filter, offset, models, duplicate_min)
            .map_err(|_| "索引不可用，请重新扫描".into())
    })
    .await
    .map_err(|_| "结果读取中断")?
}
#[tauri::command]
async fn folders(
    state: State<'_, Arc<Desktop>>,
    id: i64,
    prefix: String,
    offset: u32,
) -> Result<Vec<witchup_core::Folder>, String> {
    let dir = state.dir.clone();
    tauri::async_runtime::spawn_blocking(move || {
        witchup_core::folders(&dir, id, &prefix, offset).map_err(|_| "目录汇总不可用".to_owned())
    })
    .await
    .map_err(|_| "读取中断")?
}
#[tauri::command]
async fn pick_scan(
    minimum: Option<u64>,
    state: State<'_, Arc<Desktop>>,
    hash: bool,
    reconcile: bool,
) -> Result<bool, String> {
    // The local candidate verifies both binaries before opening the WebView.
    if !crate::product_enabled() {
        return Err("尚未验证发布签名".into());
    }
    let image = worker_image().map_err(|_| "文件组件缺失、版本不匹配或签名未受信任")?;
    let Some(folder) = rfd::AsyncFileDialog::new()
        .set_title("选择本次允许扫描的本地目录")
        .pick_folder()
        .await
    else {
        return Ok(false);
    };
    let grant = Grant::local(folder.path(), std::slice::from_ref(&state.dir), hash)
        .map_err(|_| "无法读取该位置，或该目录受保护")?;
    let grant =
        Grant::combine(vec![grant], minimum.unwrap_or_default()).map_err(|_| "查重下限无效")?;
    begin_scan(state.inner().clone(), image, grant, reconcile, None)
}
fn begin_scan(
    state: Arc<Desktop>,
    image: Image,
    grant: Grant,
    reconcile: bool,
    choice: Option<[u8; 16]>,
) -> Result<bool, String> {
    begin_selected(state, image, grant, reconcile, choice, Vec::new())
}
fn begin_selected(
    state: Arc<Desktop>,
    image: Image,
    mut grant: Grant,
    reconcile: bool,
    choice: Option<[u8; 16]>,
    mut remaining: Vec<([u8; 16], Grant)>,
) -> Result<bool, String> {
    remaining.reverse();
    {
        let mut j = state.job.lock().unwrap();
        if j.quitting || j.paused || j.grant.is_some() || j.copy_stop.is_some() {
            return Err("当前无法开始新扫描".into());
        }
        j.scan_job.begin();
        j.model_lists.clear();
        j.grant = Some(grant.clone());
        j.saved_root = choice;
        j.pending_roots = remaining.iter().map(|(id, _)| *id).collect();
        j.sequence += 1;
        j.last = None;
        j.failure = false;
    }
    let desktop = state;
    tauri::async_runtime::spawn_blocking(move || {
        let mut collecting = !remaining.is_empty();
        let mut partial = false;
        loop {
            let progress = |s: &Summary| {
                let mut j = desktop.job.lock().unwrap();
                if grant.active() {
                    j.last = Some(s.clone());
                    j.sequence += 1
                }
            };
            let res = if reconcile {
                witchup_core::scan_reconciled(&desktop.dir, &image, &grant, progress)
            } else {
                scan(&desktop.dir, &image, &grant, progress)
            };
            let model_list = if collecting {
                res.as_ref().ok().and_then(|s| {
                    witchup_core::saved::ModelList::capture(&desktop.dir, &grant, s).ok()
                })
            } else {
                None
            };
            let mut j = desktop.job.lock().unwrap();
            if let (Some(id), Some(list)) = (j.saved_root, model_list) {
                j.model_lists.push((id, list))
            } else {
                collecting = false;
                j.model_lists.clear()
            }
            j.last = None;
            j.sequence += 1;
            if let Ok(summary) = &res {
                partial |= summary.status != "complete";
                if grant.active()
                    && !j.quitting
                    && !j.paused
                    && let Some((id, next)) = remaining.pop()
                {
                    j.pending_roots.pop();
                    j.saved_root = Some(id);
                    grant = next;
                    j.grant = Some(grant.clone());
                    continue;
                }
            }
            let stopped = !remaining.is_empty() && (!grant.active() || j.quitting || j.paused);
            j.pending_roots.clear();
            if stopped || !grant.active() || res.is_err() {
                j.model_lists.clear()
            }
            if stopped {
                j.scan_job.cancelled()
            } else {
                j.scan_job.finish(&res, grant.active(), partial)
            }
            j.failure = res.is_err() && grant.active();
            j.grant = None;
            j.pending_roots.clear();
            j.saved_root = None;
            j.patrol.running = false;
            break;
        }
    });
    Ok(true)
}
fn stop(d: &Desktop) {
    let mut j = d.job.lock().unwrap();
    if let Some(g) = &j.grant {
        g.revoke();
        j.sequence += 1;
    }
}
#[tauri::command]
fn cancel(state: State<Arc<Desktop>>) {
    stop(&state)
}
fn show(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}
#[tauri::command]
fn quit_desktop(window: tauri::WebviewWindow) {
    if window.label() == "main" && window.is_visible().unwrap_or(false) {
        tray_action(window.app_handle(), "exit");
    }
}
fn tray_action(app: &AppHandle, action: &str) {
    let d = app.state::<Arc<Desktop>>();
    match action {
        "open" => show(app),
        "scan" => {
            show(app);
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.eval("window.dispatchEvent(new Event('witchup-tray-scan'))");
            }
        }
        "cancel" => stop(&d),
        "stop_turn" => d.job.lock().unwrap().stop_proposal(),
        "pause" => {
            let mut j = d.job.lock().unwrap();
            j.paused = !j.paused;
            if j.paused {
                d.local_task.stop();
            }
            for slot in &j.batch {
                slot.pause(j.paused)
            }
            j.sequence += 1;
        }
        "exit" => {
            let busy = {
                let j = d.job.lock().unwrap();
                j.grant.is_some() || j.delegated() || j.copy_stop.is_some()
            };
            if busy
                && rfd::MessageDialog::new()
                    .set_title("退出 Witchup")
                    .set_description("退出将停止本次受托任务、扫描和暂存，并保留本机记录。")
                    .set_buttons(rfd::MessageButtons::OkCancel)
                    .show()
                    != rfd::MessageDialogResult::Ok
            {
                return;
            }
            {
                let mut j = d.job.lock().unwrap();
                j.quitting = true;
                if let Some(stop) = &j.copy_stop {
                    stop.store(true, std::sync::atomic::Ordering::Release)
                }
                j.stop_proposal();
            }
            stop(&d);
            let app = app.clone();
            std::thread::spawn(move || {
                let d = app.state::<Arc<Desktop>>();
                while {
                    let j = d.job.lock().unwrap();
                    j.grant.is_some() || j.delegated() || j.copy_stop.is_some()
                } {
                    std::thread::sleep(std::time::Duration::from_millis(50))
                }
                app.exit(0);
            });
        }
        _ => (),
    }
}
fn startup_guidance(version: Option<&str>) -> &'static str {
    if version.is_none_or(|v| v.trim().is_empty()) {
        "无法检测到可用的 Microsoft Edge WebView2 运行时。请从微软官方渠道安装或修复 WebView2 Evergreen Runtime，再重新打开 Witchup。"
    } else {
        "已检测到 WebView2 运行时。请检查本机数据目录是否可读写，以及 WebView2 能否正常启动。"
    }
}

fn product_enabled() -> bool {
    cfg!(debug_assertions) || cfg!(feature = "local-rc") && WORKER_CERT.is_some() && PIN.is_some()
}

fn main() {
    #[cfg(feature = "local-rc")]
    let _identity = match WORKER_CERT
        .and_then(|cert| witchup_core::tools::package::signed_desktop(cert).ok())
    {
        Some(pins) if worker_image().is_ok() => pins,
        _ => std::process::exit(86),
    };
    #[cfg(feature = "smoke")]
    if std::env::args_os().skip(1).eq(["--verify-worker"]) {
        std::process::exit(if WORKER_CERT.is_some() && worker_image().is_ok() {
            0
        } else {
            86
        })
    }
    let Ok(input) = witchup_core::tools::proposal::desktop_startup() else {
        std::process::exit(2)
    };
    if let Some(code) = legacy::route() {
        std::process::exit(code)
    }
    if cfg!(debug_assertions) && std::env::args_os().nth(1).is_some_and(|s| s == "--canary") {
        let p = "read-only.probe";
        if std::fs::read(p).is_ok_and(|v| v == b"disposable")
            && std::fs::File::options()
                .write(true)
                .open(p)
                .is_err_and(|e| e.kind() == std::io::ErrorKind::PermissionDenied)
        {
            println!("CANARY_DENIED");
            return;
        }
        std::process::exit(2)
    }
    let result = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| show(app)))
        .setup(move |app| {
            #[cfg(feature = "smoke")]
            let tmp = tempfile::tempdir()?;
            #[cfg(feature = "smoke")]
            let dir = smoke::directory(&tmp).map_err(std::io::Error::other)?;
            #[cfg(not(feature = "smoke"))]
            let dir = app.path().app_local_data_dir()?;
            std::fs::create_dir_all(&dir)?;
            recover(&dir).map_err(std::io::Error::other)?;
            app.manage(Arc::new(Desktop {
                observer: Default::default(),
                editor: Default::default(),
                local_task: Default::default(),
                monitor: Mutex::default(),
                processes: Default::default(),
                resident: Default::default(),
                docker: Default::default(),
                activity: Default::default(),
                explain: Default::default(),
                candidates: Mutex::default(),
                app_generation: Default::default(),
                cleanup: Mutex::default(),
                dir,
                job: Mutex::default(),
            }));
            if crate::product_enabled() && std::env::args_os().len() == 1 {
                reports::timer(app.state::<Arc<Desktop>>().inner().clone());
            }
            if crate::product_enabled() && std::env::args_os().skip(1).eq(["--local-service"]) {
                service::listen(app.state::<Arc<Desktop>>().inner().clone());
            }
            // Only a native launcher may select a scoped plan, never the WebView.
            if crate::product_enabled() && std::env::args_os().skip(1).eq(["--desktop-batch"]) {
                proposal::batch::load(app.state::<Arc<Desktop>>().inner().clone())
            } else if crate::product_enabled()
                && std::env::args_os().any(|a| a == "--desktop-proposal")
            {
                proposal::start(app.state::<Arc<Desktop>>().inner().clone(), input);
            } else if crate::product_enabled()
                && std::env::args_os().skip(1).eq(["--desktop-schedule"])
            {
                proposal::load_schedule(app.state::<Arc<Desktop>>().inner().clone());
            } else if cfg!(debug_assertions) && std::env::args_os().skip(1).eq(["--check-handoff"])
            {
                let d = app.state::<Arc<Desktop>>().inner().clone();
                d.job.lock().unwrap().handoff_check = Some(Observation::Checking);
                std::thread::spawn(move || {
                    use std::io::Read;
                    let mut b = Vec::new();
                    let observed = if std::io::stdin().take(1537).read_to_end(&mut b).is_ok() {
                        witchup_core::tools::bridge::observe_handoff(&b)
                    } else {
                        Observation::Unavailable
                    };
                    let mut j = d.job.lock().unwrap();
                    j.handoff_check = Some(observed);
                    j.sequence += 1;
                });
            } else if cfg!(debug_assertions) && std::env::args_os().any(|a| a == "--check-active") {
                let d = app.state::<Arc<Desktop>>().inner().clone();
                d.job.lock().unwrap().startup_check = Some(Observation::Checking);
                std::thread::spawn(move || {
                    use std::io::Read;
                    let mut b = Vec::new();
                    let observed = if std::io::stdin().take(1025).read_to_end(&mut b).is_ok() {
                        witchup_core::tools::bridge::observe(&b)
                    } else {
                        Observation::Unavailable
                    };
                    let mut j = d.job.lock().unwrap();
                    j.startup_check = Some(observed);
                    j.sequence += 1;
                });
            }
            let item = |id, text| MenuItem::with_id(app, id, text, true, None::<&str>);
            let open = item("open", "打开 Witchup")?;
            let scan_folder = item("scan", "选择目录盘点（仅文件属性）…")?;
            let pause = item("pause", "暂停或恢复新任务")?;
            let stop_turn = item("stop_turn", "停止本次受托任务")?;
            let cancel = item("cancel", "取消当前扫描")?;
            let quit = item("exit", "退出 Witchup")?;
            let menu = Menu::with_items(
                app,
                &[&open, &scan_folder, &pause, &cancel, &stop_turn, &quit],
            )?;
            TrayIconBuilder::with_id("witchup")
                .tooltip("Witchup")
                .icon(app.default_window_icon().unwrap().clone())
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_tray_icon_event(|tray, event| {
                    if matches!(
                        event,
                        TrayIconEvent::Click {
                            button: MouseButton::Left,
                            button_state: MouseButtonState::Up,
                            ..
                        }
                    ) {
                        show(tray.app_handle())
                    }
                })
                .on_menu_event(|app, event| tray_action(app, event.id().as_ref()))
                .build(app)?;
            #[cfg(feature = "smoke")]
            smoke::start(app.handle().clone(), tmp);
            Ok(())
        })
        .on_window_event(|w, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                if let Some(state) = w.try_state::<Arc<Desktop>>() {
                    state.local_task.stop();
                }
                if let Some(state) = w.try_state::<Arc<Desktop>>()
                    && let Ok(mut local) = state.monitor.lock()
                {
                    local.stop();
                    state.processes.clear();
                    state.resident.clear();
                    state.docker.clear();
                    state.activity.stop();
                    state.explain.clear();
                    state.editor.clear();
                    state.observer.stop();
                }
                let _ = w.hide();
            }
        })
        .invoke_handler(tauri::generate_handler![
            quit_desktop,
            processes::read_processes,
            processes::process_action,
            processes::close_processes,
            resident::read_models,
            resident::close_models,
            model_review::model_review,
            model_review::model_publishers,
            observe::observe_local,
            observe::stop_observing,
            edits::local_edits,
            local_task::local_task,
            local_task::end_local_task,
            edits::close_editor,
            environment::environment_action,
            explain::ticket_review,
            explain::explain_local,
            explain::close_explanation,
            activity::start_activity,
            activity::stop_activity,
            activity::sample_activity,
            activity::activity_history,
            docker::read_docker,
            docker::close_docker,
            docker::docker_action,
            resident::unload_model,
            snapshot,
            proposal::batch::batch_action,
            proposal::batch::batch_start,
            proposal::pair_local,
            proposal::disconnect_local,
            proposal::probe_local,
            proposal::dispatch,
            proposal::approve_proposal,
            proposal::apply_filter_change,
            proposal::stop_proposal,
            proposal::sync_stop,
            proposal::latest_answer,
            scans,
            results,
            cleanup::cleanup_discard,
            cleanup::cleanup_operation,
            cleanup::cleanup_records,
            cleanup::file_preference,
            cleanup::weight_action,
            cleanup::completed_estimate,
            cleanup::completed_dependencies,
            cleanup::checkout_status,
            cleanup::local_delivery,
            cleanup::completed_tree,
            cleanup::remote_delivery,
            cleanup::cleanup_pick,
            cleanup::cleanup_probe,
            cleanup::cleanup_hold,
            vault::locate,
            vault::stage_copy,
            vault::review_backups,
            vault::cancel_copy,
            folders,
            proposal::recent_tasks,
            proposal::selected_answer,
            pick_scan,
            reports::patrol,
            startup::login_entry,
            startup::uri_entry,
            service::local_status,
            projects::project_index,
            choices::scan_choices,
            choices::list_disks,
            choices::scan_disks,
            choices::batch_models,
            choices::scan_choice,
            cancel,
            diagnostics::inspect_install,
            diagnostics::selected_capacity,
            applications::installed,
            applications::cache_preview,
            applications::cache_apply,
            applications::clear_installed,
            applications::app_settings,
            start_local,
            read_local,
            stop_local
        ])
        .run(tauri::generate_context!());
    if result.is_err() {
        rfd::MessageDialog::new()
            .set_title("Witchup 无法启动")
            .set_description(startup_guidance(tauri::webview_version().ok().as_deref()))
            .show();
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn runtime_guidance_works_without_a_webview() {
        for value in [None, Some("  ")] {
            assert!(super::startup_guidance(value).contains("安装或修复 WebView2"));
        }
        let detected = super::startup_guidance(Some("123.0.0.0"));
        assert!(detected.contains("数据目录"));
        assert!(!detected.contains("安装或修复"));
    }
}
