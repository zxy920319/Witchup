#![windows_subsystem = "windows"]
mod language;
mod install;
mod duplicates;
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
use wumode_core::model_settings::{self, Preference, Saved, Use};
use wumode_core::monitor::{Local, Reading};
use wumode_core::tools::bridge::Observation;
use wumode_core::{Grant, Image, InventoryCleanup, Item, Summary, history, recover_for_startup, scan};
include!(concat!(env!("OUT_DIR"), "/worker.rs"));
fn worker_image() -> wumode_core::Result<Image> {
    let path = std::env::current_exe()?.with_file_name("WuMode-File-Worker.exe");
    let digest = PIN.ok_or("worker unavailable")?;
    match WORKER_CERT {
        Some(cert) => wumode_core::tools::package::signed_worker(&path, digest, cert),
        None if cfg!(debug_assertions) => Ok(Image { path, digest }),
        None => Err("unsigned build".into()),
    }
}
mod activity;
mod applications;
mod choices;
mod folder_confirm;
mod cleanup;
mod diagnostics;
mod overview;
mod owner_access;
mod project_browser;
mod meter;
mod docker;
mod edits;
mod explain;
mod legacy;
mod local_task;
mod model_review;
mod processes;
mod project_link;
mod projects;
mod proposal;
mod reports;
mod worktree_patrol;
mod resident;
mod service;
#[cfg(feature = "smoke")]
mod smoke;
mod startup;
mod vault;

#[derive(Default)]
struct Job {
    inventory_maintenance: Option<Maintenance>,
    duplicate: Option<duplicates::Run>,
    client_revoked: bool,
    binding_epoch: u64,
    workspace_access: wumode_core::tools::bridge::workspace::Monitor,
    project_catalog: project_link::Catalog,
    inspecting: bool,
    binding: Option<wumode_core::tools::bridge::Binding>,
    pairing: Option<wumode_core::tools::bridge::Pairing>,
    batch: Vec<proposal::batch::Slot>,
    handoff_check: Option<Observation>,
    schedule: Option<wumode_core::tools::proposal::Schedule>,
    pairing_busy: bool,
    service: wumode_core::service::Service,
    tracking: Arc<Mutex<meter::Watch>>,
    scan_job: service::Ticket,
    patrol: reports::Plan,
    binding_event: Option<proposal::BindingEvent>,
    schedule_error: bool,
    card: Option<proposal::Card>,
    startup_check: Option<Observation>,
    grant: Option<Grant>,
    scan_generation: u64,
    saved_root: Option<[u8; 16]>,
    pending_roots: Vec<[u8; 16]>,
    model_lists: Vec<([u8; 16], wumode_core::saved::ModelList)>,
    last: Option<Summary>,
    sequence: u64,
    paused: bool,
    update_until: Option<std::time::Instant>,
    quitting: bool,
    failure: bool,
}
struct Desktop {
    duplicate_report: Mutex<Option<(String, wumode_core::duplicates::Report)>>,
    tree_query: Mutex<()>,
    model_query: Mutex<()>,
    cpu_request: Mutex<Option<(u64, u32)>>,
    rebuilding: std::sync::atomic::AtomicBool,
    cleanup: Mutex<cleanup::Session>,
    monitor: Mutex<Local>,
    revoked: Mutex<Option<tauri::ipc::Channel<u64>>>,
    background: Mutex<Option<std::sync::mpsc::Sender<()>>>,
    editor: edits::Editor,
    local_task: local_task::Scope,
    processes: processes::Session,
    resident: resident::Session,
    docker: docker::Session,
    activity: activity::Tracker,
    explain: explain::Panel,
    app_generation: std::sync::atomic::AtomicU64,
    candidates: Mutex<wumode_core::tools::Registry>,
    dir: PathBuf,
    job: Mutex<Job>,
}
#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum Maintenance {
    Running,
    Deferred,
}

impl Desktop {
    fn maintain_inventory(self: &Arc<Self>, mut cleanup: InventoryCleanup) {
        if !cleanup.pending() {
            return;
        }
        self.job.lock().unwrap().inventory_maintenance = Some(Maintenance::Running);
        let state = Arc::downgrade(self);
        let worker = std::thread::Builder::new()
            .name("inventory-maintenance".into())
            .spawn(move || {
                while let Some(desktop) = state.upgrade() {
                    // Never hold the desktop mutex during SQLite I/O. Give
                    // foreground scans priority and let shutdown interrupt us.
                    let pause = {
                        let job = desktop.job.lock().unwrap();
                        if job.quitting {
                            return;
                        }
                        job.grant.is_some() || job.paused || job.draining()
                    };
                    if pause {
                        std::thread::sleep(std::time::Duration::from_millis(250));
                        continue;
                    }
                    match cleanup.step() {
                        Ok(true) => std::thread::sleep(std::time::Duration::from_millis(2)),
                        result => {
                            desktop.finish_maintenance(result.is_err());
                            break;
                        }
                    }
                }
            });
        if worker.is_err() {
            self.finish_maintenance(true);
        }
    }

    fn finish_maintenance(&self, deferred: bool) {
        let mut job = self.job.lock().unwrap();
        job.inventory_maintenance = deferred.then_some(Maintenance::Deferred);
        job.sequence += 1;
    }

    fn local(dir: PathBuf) -> Self {
        Self {
            duplicate_report: Mutex::default(),
            tree_query: Mutex::default(),
            model_query: Mutex::default(),
            cpu_request: Mutex::default(),
            rebuilding: Default::default(),
            monitor: Mutex::new(Local::with_history(&dir)),
            revoked: Mutex::default(),
            background: Mutex::default(),
            editor: Default::default(),
            local_task: Default::default(),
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
        }
    }
}
impl Job {
    fn draining(&self) -> bool {
        self.update_until
            .is_some_and(|until| std::time::Instant::now() < until)
    }
    fn expire_pairing(&mut self) {
        if self.pairing.as_ref().is_some_and(|p| p.expired()) {
            self.invalidate_binding();
            self.startup_check = Some(Observation::Expired);
        }
    }
    fn invalidate_binding(&mut self) -> u64 {
        self.workspace_access.invalidate();
        self.client_revoked = true;
        // A task-only launch has no startup check, but its old approval
        // must still fail and both polling streams need a new sequence.
        if let Some(card) = self.card.as_mut() {
            card.invalidate_display();
        }
        for slot in &self.batch {
            slot.invalidate_display();
        }
        if self.startup_check.is_some() {
            self.binding_epoch += 1;
            self.startup_check = Some(Observation::Unavailable);
            self.pairing = None;
        }
        self.sequence += 1;
        self.sequence
    }

    fn finish_inspection(
        &mut self,
        epoch: u64,
        result: (Observation, Option<wumode_core::tools::bridge::Pairing>),
    ) {
        self.inspecting = false;
        if !self.quitting && epoch == self.binding_epoch {
            self.startup_check = Some(result.0);
            self.pairing = result.1;
            self.expire_pairing();
        }
        self.sequence += 1;
    }

    fn admit_scan(&mut self, grant: Grant) -> Result<(), String> {
        if self.quitting
            || self.paused
            || self.draining()
            || self.duplicate.is_some()
            || self.grant.is_some()
        {
            return Err("当前无法开始新扫描".into());
        }
        self.sequence += 1;
        self.scan_generation = self.sequence;
        self.grant = Some(grant);
        self.last = None;
        self.failure = false;
        Ok(())
    }

    fn active_scan(&self) -> Option<u64> {
        self.grant
            .as_ref()?
            .active()
            .then_some(self.scan_generation)
    }

    fn cancel_scan(&mut self, generation: u64) -> bool {
        if self.active_scan() != Some(generation) {
            return false;
        }
        self.grant.as_ref().unwrap().revoke();
        self.sequence += 1;
        true
    }

    fn pending_work(&self) -> bool {
        self.duplicate.is_some() || self.grant.is_some() || self.delegated()
    }

    fn exit_notice(&self) -> Option<&'static str> {
        use wumode_core::tools::proposal::Phase;
        match self.card.as_ref().map(|card| card.phase) {
            Some(Phase::Unknown) => Some(
                "受托任务结果尚未核实，无法确认进程是否已退出。退出会取消当前扫描并保留本机记录，不会停止外部工具。",
            ),
            Some(Phase::StoppedPending) => Some(
                "受托进程已退出，Hub 停止回执仍待同步。退出会取消当前扫描并保留本机记录，不会停止外部工具。",
            ),
            _ if self.pending_work() => Some(
                "退出会请求停止本次受托任务、复制和扫描，并保留本机记录。独立启动的外部工具不受影响。",
            ),
            _ => None,
        }
    }
}
#[tauri::command]
fn start_local(
    state: State<Arc<Desktop>>,
    window: tauri::WebviewWindow,
    revoked: tauri::ipc::Channel<u64>,
    scope: wumode_core::monitor::Scope,
) -> Option<u64> {
    if window.label() != "main" || !window.is_visible().ok()? || state.job.lock().ok()?.quitting {
        return None;
    }
    // Only an explicit opt-in starts a new generation. Restoring the window
    // reads the original one, so a late stop cannot revoke a newer opt-in.
    let mut local = state.monitor.lock().ok()?;
    let mut channel = state.revoked.lock().ok()?;
    let id = local.reserve(scope)?;
    *channel = Some(revoked);
    Some(id)
}
#[tauri::command]
fn cancel_cpu(state: State<Arc<Desktop>>, generation: u64, request: u32) {
    if let Ok(mut pending) = state.cpu_request.lock()
        && *pending == Some((generation, request))
    {
        *pending = None;
    }
}
#[tauri::command]
async fn explain_cpu(
    app: AppHandle,
    window: tauri::WebviewWindow,
    generation: u64,
    request: u32,
) -> Result<wumode_core::explanation::Assessment, &'static str> {
    let desktop = app.state::<Arc<Desktop>>().inner().clone();
    if window.label() != "main" || !window.is_visible().unwrap_or(false) {
        return Err("changed");
    }
    let key = Some((generation, request));
    {
        let mut pending = desktop.cpu_request.lock().map_err(|_| "busy")?;
        if pending.is_some() {
            return Err("busy");
        }
        *pending = key;
    }
    let worker = desktop.clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        let _one = worker.model_query.try_lock().map_err(|_| "busy")?;
        let active = || {
            window.is_visible().unwrap_or(false)
                && worker.cpu_request.lock().is_ok_and(|v| *v == key)
                && worker
                    .monitor
                    .lock()
                    .is_ok_and(|m| m.active() == Some(generation))
                && worker.job.lock().is_ok_and(|j| !j.quitting)
        };
        if !active() {
            return Err("changed");
        }
        let rows = worker
            .monitor
            .lock()
            .map_err(|_| "changed")?
            .history(generation)
            .ok_or("changed")?;
        model_settings::cpu::explain(&worker.dir, generation, &rows, active, |preview| {
            rfd::MessageDialog::new().set_parent(&window)
                .set_title(crate::language::text("核对本次 CPU 分析与数据去向"))
                .set_description(crate::language::text(preview))
                .set_buttons(rfd::MessageButtons::OkCancel)
                .show()
                == rfd::MessageDialogResult::Ok
        })
    })
    .await;
    let mut pending = desktop.cpu_request.lock().map_err(|_| "changed")?;
    if *pending != key {
        return Err("changed");
    }
    *pending = None;
    result.map_err(|_| "provider")?
}
#[tauri::command]
async fn local_residents(
    app: AppHandle,
    window: tauri::WebviewWindow,
    generation: u64,
) -> Result<wumode_core::monitor::ollama::Resident, &'static str> {
    let desktop = app.state::<Arc<Desktop>>().inner().clone();
    tauri::async_runtime::spawn_blocking(move ||{
        let _one=desktop.model_query.try_lock().map_err(|_|"busy")?;
        let active=||window.label()=="main" && window.is_visible().unwrap_or(false)
            && desktop.monitor.lock().ok().and_then(|m|m.active())==Some(generation);
        if !active() || rfd::MessageDialog::new().set_parent(&window).set_title(crate::language::text("本机模型状态"))
            .set_description(crate::language::text("仅本次读取 http://127.0.0.1:11434/api/ps，显示驻留模型名称。不会发送文件、问题或凭据。"))
            .set_buttons(rfd::MessageButtons::OkCancel).show()!=rfd::MessageDialogResult::Ok{return Err("denied")}
        wumode_core::monitor::ollama::read(active).ok_or("offline")
    }).await.map_err(|_|"offline")?
}
#[tauri::command]
async fn system_timeline(
    app: AppHandle,
    window: tauri::WebviewWindow,
    generation: Option<u64>,
    local_after: u64,
    hub_after: u64,
) -> Option<wumode_core::monitor::timeline::Timeline> {
    if window.label() != "main" || !window.is_visible().ok()? {
        return None;
    }
    let state = app.state::<Arc<Desktop>>();
    let desktop = state.inner().clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        let snapshot = {
            let local = desktop.monitor.lock().ok()?;
            match generation {
                Some(id) => local.timeline(id, local_after, hub_after)?,
                None => local.paused_history()?,
            }
        };
        Some(snapshot.with_saved(local_after == 0, hub_after == 0))
    })
    .await
    .ok()??;
    if !window.is_visible().ok()? || state.monitor.lock().ok()?.cancellable() != generation {
        return None;
    }
    Some(result)
}
#[tauri::command]
async fn clear_monitor_history(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
) -> Result<(), ()> {
    if window.label() != "main" || !window.is_visible().unwrap_or(false) {
        return Err(());
    }
    let desktop = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        desktop
            .monitor
            .lock()
            .map_err(|_| ())?
            .clear_history()
            .then_some(())
            .ok_or(())
    })
    .await
    .map_err(|_| ())?
}
#[tauri::command]
fn refresh_services(app: AppHandle, window: tauri::WebviewWindow, generation: u64) -> Option<u64> {
    if window.label() != "main" || !window.is_visible().ok()? {
        return None;
    }
    app.state::<Arc<Desktop>>()
        .monitor
        .lock()
        .ok()?
        .refresh_services(generation)
}
#[tauri::command]
async fn read_local(
    app: AppHandle,
    window: tauri::WebviewWindow,
    generation: u64,
) -> Option<Vec<Reading>> {
    if window.label() != "main" {
        return None;
    }
    if !window.is_visible().ok()? {
        return Some(Vec::new());
    }
    let desktop = app.state::<Arc<Desktop>>().inner().clone();
    if !desktop.monitor.lock().ok()?.confirm_read(generation) {
        return None;
    }
    let worker = desktop.clone();
    let history = tauri::async_runtime::spawn_blocking(move || {
        Local::sample_shared(&worker.monitor, generation)
    })
    .await
    .ok()??;
    if !window.is_visible().ok()? {
        return Some(Vec::new());
    }
    (desktop.monitor.lock().ok()?.active() == Some(generation)).then_some(history)
}
#[derive(Serialize)]
struct TreeReading {
    device: &'static str,
    source: &'static str,
    generation: u64,
    #[serde(flatten)]
    snapshot: wumode_core::monitor::tree::Snapshot,
}

#[tauri::command]
async fn desktop_tree(
    app: AppHandle,
    window: tauri::WebviewWindow,
    generation: u64,
) -> Option<TreeReading> {
    if window.label() != "main" || !window.is_visible().ok()? {
        return None;
    }
    let desktop = app.state::<Arc<Desktop>>().inner().clone();
    let response = tauri::async_runtime::spawn_blocking(move || {
        let _one = desktop.tree_query.try_lock().ok()?;
        if desktop.monitor.lock().ok()?.active() != Some(generation) {
            return None;
        }
        // Never hold the grant lock during a system call.
        let result = wumode_core::monitor::tree::snapshot()?;
        if desktop.monitor.lock().ok()?.active() != Some(generation) {
            return None;
        }
        Some(result)
    })
    .await
    .ok()??;
    window.is_visible().ok()?.then_some(TreeReading {
        device: "local",
        source: "Windows Tool Help",
        generation,
        snapshot: response,
    })
}
// A hidden window cannot drive timers reliably. Dropping the only sender
// wakes the sampler immediately. A stale generation cannot restart a grant.
fn sample_hidden(state: &Arc<Desktop>) {
    let Ok(mut slot) = state.background.lock() else {
        return;
    };
    if slot.is_some() {
        return;
    }
    let Some(id) = state.monitor.lock().ok().and_then(|local| local.active()) else {
        return;
    };
    let (tx, rx) = std::sync::mpsc::channel();
    let weak = Arc::downgrade(state);
    if std::thread::Builder::new()
        .name("monitor-hidden".into())
        .spawn(move || {
            while let Err(std::sync::mpsc::RecvTimeoutError::Timeout) =
                rx.recv_timeout(std::time::Duration::from_secs(10))
            {
                let Some(desktop) = weak.upgrade() else { break };
                if Local::sample_shared(&desktop.monitor, id).is_none() {
                    break;
                }
            }
        })
        .is_ok()
    {
        *slot = Some(tx);
    }
}
#[tauri::command]
fn stop_local(state: State<Arc<Desktop>>, generation: u64) -> Result<(), ()> {
    end_subscription(&state, Some(generation), false).map(|_| ())
}
#[derive(Serialize)]
struct AccessStatus {
    computer: Option<String>,
    version: &'static str,
    receiver_check: Option<&'static str>,
    sequence: u64,
    can_recheck: bool,
    check: Option<Observation>,
    pairing: Option<wumode_core::tools::bridge::Pairing>,
    scan: Option<u64>,
    hashing: bool,
    monitor: Option<(u64, wumode_core::monitor::Scope)>,
}

#[tauri::command]
async fn optional_versions(window: tauri::WebviewWindow) -> Result<impl Serialize, ()> {
    let visible = || window.label() == "main" && window.is_visible().unwrap_or(false);
    if !visible() {
        return Err(());
    }
    let result = tauri::async_runtime::spawn_blocking(|| {
        static CHECK: Mutex<()> = Mutex::new(());
        let _guard = CHECK.try_lock().map_err(|_| ())?;
        Ok::<_, ()>(wumode_core::tools::bridge::installation::optional_versions())
    })
    .await
    .map_err(|_| ())??;
    visible().then_some(result).ok_or(())
}
#[tauri::command]
async fn preview_update(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<Desktop>>,
) -> Result<Option<wumode_core::update::Preview>, ()> {
    let visible = || window.label() == "main" && window.is_visible().unwrap_or(false);
    if !visible() || VERIFIED.get() != Some(&true) {
        return Err(());
    }
    let pin = PIN.ok_or(())?;
    let Some(folder) = rfd::AsyncFileDialog::new().set_parent(&window)
        .set_title(crate::language::text("选择包含 components.json 的本地版本目录"))
        .pick_folder()
        .await
    else {
        return Ok(None);
    };
    if !visible() {
        return Err(());
    }
    let dir = folder.path().to_owned();
    let data = state.dir.clone();
    let mut report = tauri::async_runtime::spawn_blocking(move || {
        wumode_core::update::preview(dir, env!("CARGO_PKG_VERSION"), pin, &data).map_err(|_| ())
    })
    .await
    .map_err(|_| ())??;
    augment_activity(&state, &mut report.activity);
    visible().then_some(Some(report)).ok_or(())
}
fn augment_activity(state: &Desktop, activity: &mut wumode_core::update::Activity) {
    activity.holds |= state.cleanup.try_lock().is_err();
    if let Ok(job) = state.job.try_lock() {
        use wumode_core::tools::proposal::Phase;
        activity.scans |= job.grant.is_some() || job.duplicate.is_some();
        activity.delegations |= job.batch.iter().any(|slot| slot.busy());
        activity.unknown |= job.quitting || job.inspecting || job.pairing_busy;
        if let Some(card) = &job.card {
            match card.phase {
                Phase::Unknown => activity.unknown = true,
                Phase::StoppedPending => activity.receipts = true,
                Phase::Review | Phase::ChangeReview | Phase::Waiting => activity.approvals = true,
                phase if !phase.finished() => activity.delegations = true,
                _ => {}
            }
        }
    } else {
        activity.unknown = true
    }
}
#[derive(Serialize)]
struct DrainStatus {
    draining: bool,
    activity: wumode_core::update::Activity,
}
#[tauri::command]
async fn update_drain(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<Desktop>>,
    enable: Option<bool>,
) -> Result<DrainStatus, ()> {
    if window.label() != "main" || !window.is_visible().unwrap_or(false) {
        return Err(());
    }
    {
        let mut job = state.job.try_lock().map_err(|_| ())?;
        if job.quitting {
            return Err(());
        }
        if let Some(on) = enable {
            // Separate from tray pause. Already-running copies must be allowed to finish.
            job.update_until =
                on.then(|| std::time::Instant::now() + std::time::Duration::from_secs(600));
            job.sequence += 1;
        }
    }
    let dir = state.dir.clone();
    let mut activity =
        tauri::async_runtime::spawn_blocking(move || wumode_core::update::activity(&dir))
            .await
            .map_err(|_| ())?;
    augment_activity(&state, &mut activity);
    let draining = state.job.try_lock().map_err(|_| ())?.draining();
    Ok(DrainStatus { draining, activity })
}
#[tauri::command]
async fn local_models(window: tauri::WebviewWindow, port: u16) -> Result<Vec<String>, ()> {
    if window.label() != "main" || !window.is_visible().unwrap_or(false) {
        return Err(());
    }
    tauri::async_runtime::spawn_blocking(move || {
        model_settings::assistant::discover(port).map_err(|_| ())
    })
    .await
    .map_err(|_| ())?
}
#[tauri::command]
async fn assistant_boards(window: tauri::WebviewWindow) -> Result<Vec<String>, ()> {
    if window.label() != "main" || !window.is_visible().unwrap_or(false) || !product_enabled() {
        return Err(());
    }
    tauri::async_runtime::spawn_blocking(|| {
        wumode_core::tools::bridge::assistant_boards().map_err(|_| ())
    })
    .await
    .map_err(|_| ())?
}
#[tauri::command]
fn assistant_pause(app: AppHandle, window: tauri::WebviewWindow) -> Result<(), ()> {
    if window.label() != "main" || !window.is_visible().unwrap_or(false) {
        return Err(());
    }
    tray_action(&app, "pause");
    Ok(())
}
#[tauri::command]
async fn development_history(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    sync: bool,
) -> Result<serde_json::Value, String> {
    if window.label() != "main"
        || !window.is_visible().unwrap_or(false)
        || state.job.lock().unwrap().quitting
    {
        return Err("unavailable".into());
    }
    let dir = state.dir.clone();
    tauri::async_runtime::spawn_blocking(move || {
        wumode_core::model_settings::assistant::development_history(&dir, sync)
    })
    .await
    .map_err(|_| "unavailable".to_string())?
    .map_err(|_| "unavailable".to_string())
}
#[tauri::command]
async fn mobile_development(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    device: String,
    agent: String,
    enable: bool,
) -> Result<(), &'static str> {
    if window.label() != "main" || !window.is_visible().unwrap_or(false) || !product_enabled() {
        return Err("connection");
    }
    if enable && RECEIVER_CHECK.get() != Some(&"verified") {
        return Err("client");
    }
    let dir = state.dir.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let repo = if enable {
            let Some(path) = rfd::FileDialog::new().set_parent(&window)
                .set_title(crate::language::text("选择已绑定的本地 Git 仓库"))
                .pick_folder()
            else {
                return Ok(());
            };
            Some(path)
        } else {
            None
        };
        wumode_core::model_settings::assistant::development(&dir, &device, repo, &agent, |remote| {
            rfd::MessageDialog::new().set_parent(&window)
                .set_title(crate::language::text("允许手机派发给这个工具？"))
                .set_description(crate::language::text(format!(
                    "{remote}\n允许已配对 Hub 的该项目使用该工具当前本机账户，含后续同一系统用户的登录变更。任务、指令、规格与代码上下文会发送到该工具的模型服务商进行评审和开发，可能计费。工作树不提供文件隔离，结果摘要和待决问题回到工单。派发时勾选交付可推送新分支、创建草稿 PR，并在人工合并后核验关票。不会自动合并或发布。每次派发无需电脑确认。"
                )))
                .set_buttons(rfd::MessageButtons::YesNo)
                .show() == rfd::MessageDialogResult::Yes
        })
    })
    .await
    .map_err(|_| "connection")?
}
#[tauri::command]
async fn assistant_connection(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    start: Option<String>,
    forget: Option<String>,
    open: bool,
) -> Result<model_settings::assistant::Status, ()> {
    if window.label() != "main" || !window.is_visible().unwrap_or(false) || !product_enabled() {
        return Err(());
    }
    let desktop = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let disconnect = forget.is_some();
        let mut result =
            model_settings::assistant::settings(&desktop.dir, start, forget).map_err(|_| ())?;
        if let Some(link) = result.as_object_mut() {
            link.insert("receiverCheck".into(), serde_json::json!(RECEIVER_CHECK.get()));
        }
        if disconnect {
            desktop.monitor.lock().map_err(|_| ())?.sync_host(None);
        }
        if result["monitor"] == true {
            result["monitorCheck"] =
                serde_json::json!(desktop.monitor.lock().map_err(|_| ())?.monitor_check());
        }
        if open {
            let url = result["link"].as_str().ok_or(())?;
            if !url.starts_with("https://") {
                return Err(());
            }
            let wide = url.encode_utf16().chain([0]).collect::<Vec<_>>();
            let ok = unsafe {
                windows_sys::Win32::UI::Shell::ShellExecuteW(
                    std::ptr::null_mut(),
                    windows_sys::w!("open"),
                    wide.as_ptr(),
                    std::ptr::null(),
                    std::ptr::null(),
                    1,
                )
            };
            if (ok as isize) <= 32 {
                return Err(());
            }
        }
        Ok(result)
    })
    .await
    .map_err(|_| ())?
}
#[tauri::command]
fn show_tray_menu(
    window: tauri::WebviewWindow,
    menu: State<'_, Menu<tauri::Wry>>,
) -> Result<(), ()> {
    if window.label() != "main" || !window.is_visible().unwrap_or(false) {
        return Err(());
    }
    window.popup_menu(menu.inner()).map_err(|_| ())
}
#[tauri::command]
async fn codex_available(window: tauri::WebviewWindow) -> Result<bool, ()> {
    if window.label() != "main" || !window.is_visible().unwrap_or(false) {
        return Err(());
    }
    tauri::async_runtime::spawn_blocking(|| {
        wumode_core::tools::harness::codex_available().map_err(|_| ())
    })
    .await
    .map_err(|_| ())?
}
#[tauri::command]
async fn dsh_available(window: tauri::WebviewWindow) -> Result<bool, ()> {
    if window.label() != "main" || !window.is_visible().unwrap_or(false) {
        return Err(());
    }
    tauri::async_runtime::spawn_blocking(|| {
        wumode_core::tools::harness::dsh_available().map_err(|_| ())
    })
    .await
    .map_err(|_| ())?
}
#[tauri::command]
async fn agy_available(window: tauri::WebviewWindow) -> Result<bool, ()> {
    if window.label() != "main" || !window.is_visible().unwrap_or(false) {
        return Err(());
    }
    tauri::async_runtime::spawn_blocking(|| {
        wumode_core::tools::harness::agy_available().map_err(|_| ())
    })
    .await
    .map_err(|_| ())?
}
#[tauri::command]
async fn grok_available(window: tauri::WebviewWindow) -> Result<bool, ()> {
    if window.label() != "main" || !window.is_visible().unwrap_or(false) {
        return Err(());
    }
    tauri::async_runtime::spawn_blocking(|| {
        wumode_core::tools::harness::grok_available().map_err(|_| ())
    })
    .await
    .map_err(|_| ())?
}
#[tauri::command]
async fn codebuddy_available(window: tauri::WebviewWindow) -> Result<bool, ()> {
    if window.label() != "main" || !window.is_visible().unwrap_or(false) {
        return Err(());
    }
    tauri::async_runtime::spawn_blocking(|| {
        wumode_core::tools::harness::codebuddy_available().map_err(|_| ())
    })
    .await
    .map_err(|_| ())?
}
#[tauri::command]
async fn ai_catalog(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    remove: Option<Preference>,
) -> Result<Vec<Preference>, ()> {
    if window.label() != "main" || !window.is_visible().unwrap_or(false) {
        return Err(());
    }
    let dir = state.dir.clone();
    tauri::async_runtime::spawn_blocking(move || {
        model_settings::catalog(&dir, remove).map_err(|_| ())
    })
    .await
    .map_err(|_| ())?
}
#[tauri::command]
async fn model_settings_read(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    purpose: Use,
) -> Result<model_settings::calls::View, ()> {
    if window.label() != "main" || !window.is_visible().unwrap_or(false) {
        return Err(());
    }
    let dir = state.dir.clone();
    tauri::async_runtime::spawn_blocking(move || {
        model_settings::calls::view(&dir, purpose).map_err(|_| ())
    })
    .await
    .map_err(|_| ())?
}

#[derive(serde::Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum SettingsEdit {
    Save { preference: Preference },
    Clear,
}

#[tauri::command]
async fn model_settings_impact(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    purpose: Use,
) -> Result<bool, ()> {
    if window.label() != "main" || !window.is_visible().unwrap_or(false) {
        return Err(());
    }
    let dir = state.dir.clone();
    tauri::async_runtime::spawn_blocking(move || {
        model_settings::change_impact(&dir, purpose).map_err(|_| ())
    }).await.map_err(|_| ())?
}

#[tauri::command]
async fn model_settings_update(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    purpose: Use,
    expected: u32,
    edit: SettingsEdit,
    acknowledged: Option<bool>,
) -> Result<Option<Saved>, ()> {
    if window.label() != "main"
        || !window.is_visible().unwrap_or(false)
        || state.job.lock().map_err(|_| ())?.quitting
    {
        return Err(());
    }
    let dir = state.dir.clone();
    let preference = match edit {
        SettingsEdit::Save { preference } => Some(preference),
        SettingsEdit::Clear => None,
    };
    tauri::async_runtime::spawn_blocking(move || {
        model_settings::update_reviewed(&dir, purpose, expected, preference, acknowledged.unwrap_or(false)).map_err(|_| ())
    })
    .await
    .map_err(|_| ())?
}

#[tauri::command]
fn access_status(state: State<Arc<Desktop>>) -> Result<AccessStatus, ()> {
    let monitor = state.monitor.try_lock().map_err(|_| ())?.subscription();
    let mut job = state.job.try_lock().map_err(|_| ())?;
    job.expire_pairing();
    Ok(AccessStatus {
        computer: std::env::var("COMPUTERNAME").ok(),
        version: env!("CARGO_PKG_VERSION"),
        receiver_check: RECEIVER_CHECK.get().copied(),
        sequence: job.sequence,
        can_recheck: job.binding.is_some() && !job.inspecting,
        check: job.startup_check,
        pairing: job.pairing.clone(),
        scan: job.active_scan(),
        hashing: job.grant.as_ref().is_some_and(Grant::allows_hashing),
        monitor,
    })
}

#[tauri::command]
fn invalidate_binding(state: State<Arc<Desktop>>, window: tauri::WebviewWindow) -> Result<u64, ()> {
    if window.label() != "main" {
        return Err(());
    }
    Ok(state.job.lock().map_err(|_| ())?.invalidate_binding())
}

#[tauri::command]
fn recheck_binding(state: State<Arc<Desktop>>, window: tauri::WebviewWindow) -> bool {
    if window.label() != "main" || !window.is_visible().unwrap_or(false) {
        return false;
    }
    let d = state.inner().clone();
    let (binding, epoch) = {
        let mut job = d.job.lock().unwrap();
        if job.quitting || job.inspecting {
            return false;
        }
        let Some(binding) = job.binding.clone() else {
            return false;
        };
        job.pairing = None;
        job.inspecting = true;
        job.startup_check = Some(Observation::Checking);
        job.sequence += 1;
        (binding, job.binding_epoch)
    };
    tauri::async_runtime::spawn_blocking(move || {
        let result = binding.inspect();
        d.job.lock().unwrap().finish_inspection(epoch, result);
    });
    true
}
#[tauri::command]
fn revoke_monitor(state: State<Arc<Desktop>>, generation: u64) -> Result<bool, ()> {
    end_subscription(&state, Some(generation), true)
}
// Match sample_hidden's lock order. Release all locks before notifying the view.
fn revoke_local(state: &Desktop, expected: Option<u64>) -> Result<(), ()> {
    end_subscription(state, expected, true).map(|_| ())
}
fn end_subscription(state: &Desktop, expected: Option<u64>, notify: bool) -> Result<bool, ()> {
    let (id, channel) = {
        let mut slot = state.background.lock().map_err(|_| ())?;
        let mut local = state.monitor.lock().map_err(|_| ())?;
        let Some(id) = local.cancellable() else {
            return Ok(false);
        };
        if expected.is_some_and(|generation| generation != id) {
            return Ok(false);
        }
        slot.take();
        local.stop();
        (id, state.revoked.lock().map_err(|_| ())?.take())
    };
    if notify && let Some(channel) = channel {
        let _ = channel.send(id);
    }
    Ok(true)
}
#[derive(Serialize)]
struct View {
    inventory_maintenance: Option<Maintenance>,
    scan_generation: Option<u64>,
    capacity_notice: Option<String>,
    patrol_enabled: bool,
    patrol_growth: Vec<wumode_core::reports::Growth>,
    patrol_message: Option<String>,
    patrol_trends: Vec<String>,
    patrol_persistent: bool,
    patrol_snoozed: bool,
    remaining_roots: usize,
    model_batch: Option<u64>,
    batch: Vec<proposal::batch::Row>,
    handoff_check: Option<Observation>,
    schedule: Option<wumode_core::tools::proposal::Schedule>,
    pairing: bool,
    binding_event: Option<proposal::BindingEvent>,
    schedule_error: bool,
    proposal: Option<proposal::Card>,
    startup_check: Option<Observation>,
    busy: bool,
    paused: bool,
    start_settings: bool,
    sequence: u64,
    progress: Option<Summary>,
    failure: bool,
    ready: bool,
}

#[tauri::command]
fn snapshot(state: State<Arc<Desktop>>) -> View {
    let mut job = state.job.lock().unwrap();
    job.expire_pairing();
    #[cfg(feature = "smoke")]
    if job.startup_check != Some(Observation::Checking) {
        if let Some(s) = &job.last {
            smoke::LIVE_ID.store(s.id, std::sync::atomic::Ordering::Release);
        }
        smoke::READY.store(true, std::sync::atomic::Ordering::Release);
    }
    let (batch, sequence) = proposal::batch::snapshot(&job);
    View {
        inventory_maintenance: job.inventory_maintenance,
        scan_generation: job.active_scan(),
        remaining_roots: job.pending_roots.len(),
        model_batch: (job.grant.is_none() && job.model_lists.len() > 1).then_some(job.scan_job.id),
        capacity_notice: job.patrol.notice.clone(),
        patrol_enabled: job.patrol.config.enabled(),
        patrol_persistent: job.patrol.config.persistent,
        patrol_message: job.patrol.summary(),
        patrol_trends:job.patrol.trends(),
        patrol_snoozed: job.patrol.snoozed(),
        patrol_growth: job.patrol.growth.values().cloned().collect(),
        batch,
        proposal: job.card.as_ref().map(proposal::Card::for_view),
        handoff_check: job.handoff_check,
        schedule: job.schedule.clone(),
        pairing: job.pairing_busy,
        binding_event: job.binding_event,
        schedule_error: job.schedule_error,
        startup_check: job.startup_check,
        busy: job.grant.is_some(),
        paused: job.paused,
        start_settings: std::env::args_os().skip(1).eq(["--settings"]),
        progress: job.last.clone(),
        sequence,
        failure: job.failure,
        ready: distribution_ready() && crate::product_enabled(),
    }
}
#[tauri::command]
async fn scans(state: State<'_, Arc<Desktop>>) -> Result<Vec<Summary>, String> {
    let dir = state.dir.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mut rows = history(&dir).map_err(|_| "无法读取本机历史".to_owned())?;
        if let Ok(Some(merged))=wumode_core::combined(&dir,&rows){rows.push(merged);}
        #[cfg(feature = "smoke")]
        if let Some(s) = rows.first().filter(|s| s.status == "interrupted") {
            smoke::INTERRUPTED_ID.store(s.id, std::sync::atomic::Ordering::Release);
        }
        Ok(rows)
    })
    .await
    .map_err(|_| "历史读取中断")?
}
#[tauri::command]
async fn map_file(
    state: State<'_, Arc<Desktop>>,
    id: i64,
    path: String,
) -> Result<Item, String> {
    let dir = state.dir.clone();
    tauri::async_runtime::spawn_blocking(move || {
        wumode_core::map_file(&dir, id, &path).map_err(|_| "文件索引已变化".to_string())
    })
    .await
    .map_err(|_| "无法读取文件".to_string())?
}
#[tauri::command]
async fn directory_changes(state: State<'_, Arc<Desktop>>, id: i64, root: String) -> Result<Vec<(String, i64)>, ()> {
    let dir = state.dir.clone();
    tauri::async_runtime::spawn_blocking(move || {
        wumode_core::directory_changes(&dir, id, &root).map_err(|_| ())
    }).await.map_err(|_| ())?
}
#[tauri::command]
async fn space_map(
    state: State<'_, Arc<Desktop>>,
    id: i64,
    prefix: String,
    filter: String,
    models_only: bool,
    duplicate_min: Option<u64>,
    archive: Option<bool>,
    offset: u32,
) -> Result<Vec<wumode_core::SpaceEntry>, String> {
    let dir = state.dir.clone();
    tauri::async_runtime::spawn_blocking(move || {
        wumode_core::space_query(
            &dir, id, &prefix, &filter, models_only, offset, duplicate_min, archive.unwrap_or(false),
        )
            .map_err(|_| "空间索引不可用，请检查盘点记录".to_owned())
    })
    .await
    .map_err(|_| "空间统计中断")?
}
#[tauri::command]
async fn results(
    prefix: Option<String>,
    state: State<'_, Arc<Desktop>>,
    id: i64,
    filter: String,
    offset: u32,
    models: bool,
    duplicate_min: Option<u64>,
) -> Result<Vec<Item>, String> {
    let dir = state.dir.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let rows = wumode_core::scoped_page(
            &dir,
            id,
            &filter,
            offset,
            models,
            duplicate_min,
            prefix.as_deref().unwrap_or(""),
        )
        .map_err(|_| "索引不可用，请重新扫描".to_owned())?;
        #[cfg(feature = "smoke")]
        if !rows.is_empty() {
            smoke::RESULT_ID.store(id, std::sync::atomic::Ordering::Release);
        }
        Ok(rows)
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
) -> Result<Vec<wumode_core::Folder>, String> {
    let dir = state.dir.clone();
    tauri::async_runtime::spawn_blocking(move || {
        wumode_core::folders(&dir, id, &prefix, offset).map_err(|_| "目录汇总不可用".to_owned())
    })
    .await
    .map_err(|_| "读取中断")?
}
#[tauri::command]
async fn pick_scan(
    window: tauri::WebviewWindow,
    regular: Option<bool>,
    minimum: Option<u64>,
    state: State<'_, Arc<Desktop>>,
    hash: bool,
    reconcile: bool,
    exclude_private: bool,
) -> Result<bool, String> {
    if !distribution_ready() || !crate::product_enabled() {
        return Err("文件组件未验证，请使用原安装包修复后重新启动。".into());
    }
    let image = worker_image().map_err(|_| "文件组件缺失、版本不匹配或签名未受信任")?;
    let Some(folder) = rfd::AsyncFileDialog::new().set_parent(&window)
        .set_title(crate::language::text("选择本次允许扫描的本地目录"))
        .pick_folder()
        .await
    else {
        return Ok(false);
    };
    let Some(private) = private_roots(&window, folder.path(), exclude_private).await else {
        return Ok(false);
    };
    if hash || reconcile || minimum.unwrap_or_default()!=0{return Err("扫描仅支持文件元数据".into())}
    let grant = Grant::inventory(folder.path(), &state.dir, &private, false)
        .map_err(|_| "目录不可用或受保护。排除项必须是所选目录内的子目录。")?;
    let grant = if regular.unwrap_or(false) {
        grant
    } else {
        grant.quick().map_err(|_| "扫描范围不可用")?
    };
    if !folder_confirm::confirm_once(&window, folder.path(), &private)? || !window.is_visible().unwrap_or(false) {
        return Ok(false);
    }
    begin_scan(state.inner().clone(), image, grant, reconcile, None)
}
async fn private_roots(window: &tauri::WebviewWindow, root: &std::path::Path, enabled: bool) -> Option<Vec<PathBuf>> {
    if !enabled {
        return Some(Vec::new());
    }
    let items = rfd::AsyncFileDialog::new().set_parent(window)
        .set_directory(root)
        .set_title(crate::language::text("选择扫描时排除的私密子目录，可多选。取消将放弃本次操作"))
        .pick_folders()
        .await?;
    (!items.is_empty()).then(|| items.iter().map(|i| i.path().to_owned()).collect())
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
    grant: Grant,
    reconcile: bool,
    choice: Option<[u8; 16]>,
    remaining: Vec<([u8; 16], Grant)>,
) -> Result<bool, String> {
    run_selected(state, image, grant, reconcile, choice, remaining, false, |_| {})
}
#[cfg(feature = "smoke")]
fn monitor_begin_scan(
    state: Arc<Desktop>,
    image: Image,
    grant: Grant,
    reconcile: bool,
    observed: impl FnMut(&Summary) + Send + 'static,
) -> Result<bool, String> {
    run_selected(state, image, grant, reconcile, None, Vec::new(), false, observed)
}
fn run_selected(
    state: Arc<Desktop>,
    image: Image,
    mut grant: Grant,
    reconcile: bool,
    choice: Option<[u8; 16]>,
    mut remaining: Vec<([u8; 16], Grant)>,
    patrolling: bool,
    mut observed: impl FnMut(&Summary) + Send + 'static,
) -> Result<bool, String> {
    remaining.reverse();
    {
        let mut j = state.job.lock().unwrap();
        j.admit_scan(grant.clone())?;
        j.scan_job.begin();
        j.model_lists.clear();
        j.saved_root = choice;
        j.patrol.running = patrolling;
        j.pending_roots = remaining.iter().map(|(id, _)| *id).collect();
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
                    j.sequence += 1;
                    drop(j);
                    observed(s);
                }
            };
            let res = if reconcile {
                wumode_core::scan_reconciled(&desktop.dir, &image, &grant, progress)
            } else {
                scan(&desktop.dir, &image, &grant, progress)
            };
            // Query outside the job lock. Recheck authorization before publishing.
            let rule = {
                let j=desktop.job.lock().unwrap();
                j.patrol.rule(j.saved_root)
            };
            let growth = res.as_ref().ok()
                .filter(|s| s.status=="complete" && !s.quick && s.errors==0 && s.offline==0 && s.links==0 && grant.active())
                .and_then(|s| rule.map(|rule| reports::evaluate(&desktop.dir,rule,s.id)));
            let model_list = if collecting {
                res.as_ref().ok().and_then(|s| {
                    wumode_core::saved::ModelList::capture(&desktop.dir, &grant, s).ok()
                })
            } else {
                None
            };
            let mut j = desktop.job.lock().unwrap();
            if grant.active() && !j.quitting {
                if let Some(result) = growth {j.patrol.publish(result);}
                else if j.patrol.running {j.patrol.message=Some("巡检未完成，稍后重试，仍保留上次有效记录。".into());}
            }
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
            if let Ok(summary) = &res {
                let dir = desktop.dir.clone();
                let id = summary.id;
                tauri::async_runtime::spawn_blocking(move || {
                    let _ = wumode_core::space_page(&dir, id, "", "", false, 0);
                });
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
    if let Some(run) = &j.duplicate { run.stop(); }
    if let Some(generation) = j.active_scan() {
        j.cancel_scan(generation);
    }
}
#[tauri::command]
fn cancel(state: State<Arc<Desktop>>, generation: u64) -> bool {
    state.job.lock().unwrap().cancel_scan(generation)
}

#[cfg(all(test, feature = "smoke"))]
#[test]
fn offline_invalidates_inflight_checks_without_stopping_local_work() {
    let mut unbound = Job::default();
    assert_eq!(unbound.invalidate_binding(), 1);
    assert_eq!(unbound.invalidate_binding(), 2);
    assert!(unbound.startup_check.is_none());
    let mut job = Job {
        inspecting: true,
        startup_check: Some(Observation::Checking),
        ..Default::default()
    };
    let epoch = job.binding_epoch;
    let tmp = tempfile::tempdir().unwrap();
    job.admit_scan(Grant::local(tmp.path(), &[], false).unwrap())
        .unwrap();
    let scan = job.active_scan().unwrap();
    let floor = job.invalidate_binding();
    assert!(floor > scan);
    assert!(job.inspecting);
    job.finish_inspection(epoch, (Observation::Matched, None));
    assert!(!job.inspecting);
    assert!(job.startup_check == Some(Observation::Unavailable));
    assert!(job.cancel_scan(scan));
    job.finish_inspection(job.binding_epoch, (Observation::Mismatch, None));
    assert!(job.startup_check == Some(Observation::Mismatch));
}

#[cfg(all(test, feature = "smoke"))]
#[test]
fn update_pause_blocks_only_new_scans_and_preserves_tray_pause() {
    let root = tempfile::tempdir().unwrap();
    let grant = || Grant::local(root.path(), &[], false).unwrap();
    let mut job = Job::default();
    job.admit_scan(grant()).unwrap();
    let generation = job.active_scan().unwrap();
    job.update_until = Some(std::time::Instant::now() + std::time::Duration::from_secs(60));
    assert_eq!(job.active_scan(), Some(generation));
    assert!(job.cancel_scan(generation));
    job.grant = None;
    assert!(job.admit_scan(grant()).is_err());
    job.paused = true;
    job.update_until = Some(std::time::Instant::now());
    assert!(!job.draining());
    assert!(job.admit_scan(grant()).is_err());
    job.paused = false;
    job.admit_scan(grant()).unwrap();
}
#[cfg(all(test, feature = "smoke"))]
#[test]
fn delayed_cancel_cannot_revoke_the_next_scan() {
    let root = tempfile::tempdir().unwrap();
    let grant = || Grant::local(root.path(), &[], false).unwrap();
    let mut job = Job::default();
    job.admit_scan(grant()).unwrap();
    let old = job.active_scan().unwrap();
    job.sequence += 1;
    assert!(job.cancel_scan(old));
    let stopped = job.sequence;
    assert!(!job.cancel_scan(old));
    assert_eq!(job.sequence, stopped);
    job.grant = None;
    job.admit_scan(grant()).unwrap();
    assert!(!job.cancel_scan(old));
    let current = job.active_scan().unwrap();
    assert!(job.cancel_scan(current));
}
fn show(app: &AppHandle) {
    use std::sync::atomic::Ordering;
    if let Some(w) = app.get_webview_window("main") {
        if w.show().is_ok()
            && let Some(state) = app.try_state::<Arc<Desktop>>()
            && let Ok(mut slot) = state.background.lock()
        {
            slot.take();
        }
        let _ = w.unminimize();
        let _ = w.set_focus();
    } else if let Some(state) = app.try_state::<Arc<Desktop>>()
        && !state.job.lock().unwrap().quitting
        && !state.rebuilding.swap(true, Ordering::AcqRel)
    {
        // WebView2 creation must not block a Windows menu callback.
        let app = app.clone();
        tauri::async_runtime::spawn_blocking(move || {
            let state = app.state::<Arc<Desktop>>();
            if !state.job.lock().unwrap().quitting
                && app.get_webview_window("main").is_none()
                && let Some(config) = app.config().app.windows.iter().find(|c| c.label == "main")
                && tauri::WebviewWindowBuilder::from_config(&app, config)
                    .and_then(|b| b.build())
                    .is_err()
            {
                rfd::MessageDialog::new()
                    .set_title("WuMode")
                    .set_description(crate::language::text("主窗口未能恢复，可从托盘重试。"))
                    .show();
            }
            state.rebuilding.store(false, Ordering::Release);
        });
    }
}
fn tray_action(app: &AppHandle, action: &str) {
    let d = app.state::<Arc<Desktop>>();
    match action {
        "open" => show(app),
        "patrol" => reports::open(app),
        "scan" => {
            show(app);
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.eval("window.dispatchEvent(new Event('wumode-tray-scan'))");
            }
        }
        "cancel" => stop(&d),
        "stop_monitor" => {
            let _ = revoke_local(&d, None);
        }
        "stop_turn" => d.job.lock().unwrap().stop_proposal(),
        "pause" => {
            let mut j = d.job.lock().unwrap();
            if j.quitting {
                return;
            }
            j.paused = !j.paused;
            if j.paused {
                meter::revoke(&mut j);
                if let Some(run) = &j.duplicate { run.stop(); }
                let _ = wumode_core::tools::proposal::completion::pause(&d.dir);
                d.local_task.stop();
            }
            for slot in &j.batch {
                slot.pause(j.paused)
            }
            j.sequence += 1;
        }
        "exit" => {
            // Tray exit can also run without a visible webview.
            let exit_dialog = |app: &AppHandle| {
                let dialog = rfd::MessageDialog::new();
                match app.get_webview_window("main") {
                    Some(w) if w.is_visible().unwrap_or(false) => dialog.set_parent(&w),
                    _ => dialog,
                }
            };
            let notice = {
                let j = d.job.lock().unwrap();
                if j.quitting {
                    return;
                }
                j.exit_notice()
            };
            if let Some(message) = notice
                && exit_dialog(app)
                    .set_title(crate::language::text("退出 WuMode"))
                    .set_description(crate::language::text(message))
                    .set_buttons(rfd::MessageButtons::OkCancel)
                    .show()
                    != rfd::MessageDialogResult::Ok
            {
                return;
            }
            {
                let mut j = d.job.lock().unwrap();
                if j.quitting {
                    return;
                }
                j.quitting = true;
                j.paused = true;
                meter::revoke(&mut j);
                j.sequence += 1;
                j.stop_proposal();
            }
            let _ = revoke_local(&d, None);
            stop(&d);
            let app = app.clone();
            std::thread::spawn(move || {
                let d = app.state::<Arc<Desktop>>();
                while d.job.lock().unwrap().pending_work() {
                    std::thread::sleep(std::time::Duration::from_millis(50))
                }
                // The outcome can change during cancellation. Keep the
                // pending receipt or unconfirmed process visible at exit.
                let outcome = d.job.lock().unwrap().exit_notice();
                if let Some(message) = outcome
                    && outcome != notice
                {
                    exit_dialog(&app)
                        .set_title(crate::language::text("WuMode 退出前的任务状态"))
                        .set_description(crate::language::text(message))
                        .show();
                }
                #[cfg(feature = "smoke")]
                if smoke::TRAY_TEST.load(std::sync::atomic::Ordering::Acquire) {
                    // A distinct code prevents a second-instance forwarding exit
                    // from passing the independent-tool lifetime test.
                    let background_stopped = d.background.lock().unwrap().is_none();
                    let stopped =
                        background_stopped && d.monitor.lock().unwrap().active().is_none();
                    app.exit(if stopped { smoke::TRAY_OK } else { 115 });
                    return;
                }
                app.exit(0);
            });
        }
        _ => (),
    }
}
static RECEIVER_CHECK: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();
static VERIFIED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
fn distribution_ready() -> bool {
    if cfg!(debug_assertions) {
        PIN.is_some()
    } else {
        VERIFIED.get().copied().unwrap_or(false)
    }
}
#[tauri::command]
fn open_wumode_repository(window: tauri::WebviewWindow) -> Result<(), ()> {
    if !matches!(window.label(), "main" | "worktrees") || !window.is_visible().unwrap_or(false) {
        return Err(());
    }
    let result = unsafe {
        windows_sys::Win32::UI::Shell::ShellExecuteW(
            std::ptr::null_mut(),
            windows_sys::w!("open"),
            windows_sys::w!("https://github.com/zxy920319/WuMode-Deck"),
            std::ptr::null(),
            std::ptr::null(),
            1,
        )
    };
    if (result as isize) <= 32 {
        return Err(());
    }
    Ok(())
}
#[tauri::command]
fn quit_desktop(window: tauri::WebviewWindow) {
    if window.label() == "main" && window.is_visible().unwrap_or(false) {
        tray_action(window.app_handle(), "exit");
    }
}
fn startup_guidance(version: Option<&str>) -> &'static str {
    if version.is_none_or(|v| v.trim().is_empty()) {
        "无法检测到可用的 Microsoft Edge WebView2 运行时。请从微软官方渠道安装或修复 WebView2 Evergreen Runtime，再重新打开 WuMode。"
    } else {
        "已检测到 WebView2 运行时。请检查本机数据目录是否可读写，以及 WebView2 能否正常启动。"
    }
}

fn sync_monitor_binding(state: &Arc<Desktop>) {
    let enabled = state.job.lock().is_ok_and(|j| !j.paused && !j.quitting);
    let start = state.monitor.lock().ok().and_then(|mut m| {
        let lease = enabled
            .then(model_settings::assistant::monitor_lease)
            .flatten();
        m.sync_host(lease)
    });
    if let Some((epoch, broker, stop)) = start {
        let weak = Arc::downgrade(state);
        tauri::async_runtime::spawn(wumode_core::monitor::mqtt::subscribe(
            broker,
            stop,
            move |sample| {
                if let Some(d) = weak.upgrade()
                    && let Ok(mut m) = d.monitor.lock()
                {
                    m.host_event(epoch, sample);
                }
            },
        ));
    }
}

fn product_enabled() -> bool {
    cfg!(debug_assertions) || cfg!(feature = "local-rc") && WORKER_CERT.is_some() && PIN.is_some()
}

fn main() {
    // Diagnostic-only path must report a missing or damaged worker without launching it.
    if std::env::args_os().skip(1).eq(["--self-check"]) {
        use wumode_core::distribution;
        let runtime = tauri::webview_version().ok().filter(|v| !v.is_empty());
        let status = distribution::inspect(PIN);
        #[cfg(feature = "local-rc")]
        let status = match status {
            distribution::Status::Verified
                if WORKER_CERT
                    .and_then(|cert| wumode_core::tools::package::signed_desktop(cert).ok())
                    .is_none() =>
            {
                distribution::Status::UntrustedHost
            }
            distribution::Status::Verified if worker_image().is_err() => {
                distribution::Status::UntrustedWorker
            }
            other => other,
        };
        std::process::exit(distribution::diagnose(
            status,
            runtime.as_deref(),
            env!("CARGO_PKG_VERSION"),
        ));
    }
    #[cfg(feature = "local-rc")]
    let _identity = match WORKER_CERT
        .and_then(|cert| wumode_core::tools::package::signed_desktop(cert).ok())
    {
        Some(pins) if worker_image().is_ok() => pins,
        _ => std::process::exit(86),
    };
    if product_enabled() && std::env::args_os().skip(1).eq(["--project-status"]) {
        std::process::exit(project_browser::cli());
    }
    if product_enabled() && std::env::args_os().skip(1).eq(["--agy-usage"]) {
        match wumode_core::tools::harness::usage::antigravity(|| true) {
            Ok(data) => {println!("{data}");std::process::exit(0)},
            Err(_) => {println!(r#"{{"status":"unavailable"}}"#);std::process::exit(45)},
        }
    }
    #[cfg(feature = "local-rc")]
    if std::env::args_os().skip(1).eq(["--verify-staged-rpc"]) {
        let ok = wumode_core::tools::proposal::check_staged_rpc().is_ok();
        println!("staged_rpc_verified={ok}");
        std::process::exit(if ok { 0 } else { 45 });
    }
    #[cfg(feature = "local-rc")]
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--upgrade-login")) {
        let args: Vec<_> = std::env::args_os().skip(2).collect();
        let ok = args.len() == 1
            && args[0].to_str().is_some_and(|v| startup::upgrade_login(v).is_ok());
        std::process::exit(if ok { 0 } else { 46 });
    }
    #[cfg(feature = "smoke")]
    if std::env::args_os().skip(1).eq(["--verify-worker"]) {
        std::process::exit(if WORKER_CERT.is_some() && worker_image().is_ok() {
            0
        } else {
            86
        })
    }
    let Ok(input) = wumode_core::tools::proposal::desktop_startup() else {
        std::process::exit(2)
    };
    if std::env::args_os()
        .nth(1)
        .is_some_and(|v| v == "--local-task")
    {
        use wumode_core::client::task::{self, Action};
        if std::env::args_os().len() != 3 {
            std::process::exit(2)
        }
        let action = match std::env::args_os()
            .nth(2)
            .and_then(|s| s.into_string().ok())
            .as_deref()
        {
            Some("submit") => Action::Submit,
            Some("status") => Action::Status,
            Some("cancel") => Action::Cancel,
            _ => std::process::exit(2),
        };
        std::process::exit(task::run(action));
    }
    if std::env::args_os()
        .nth(1)
        .is_some_and(|v| v == "--local-summary")
    {
        let pid = std::env::args_os()
            .nth(2)
            .and_then(|v| v.to_str()?.parse::<u32>().ok());
        let Some(pid) = pid.filter(|p| *p > 0 && std::env::args_os().len() == 3) else {
            std::process::exit(2)
        };
        std::process::exit(wumode_core::client::summary::run(pid));
    }
    if std::env::args_os().skip(1).eq(["--client-check"]) {
        std::process::exit(wumode_core::tools::bridge::installation::run());
    }
    if std::env::args_os().skip(1).eq(["--update-check"]) {
        std::process::exit(wumode_core::update::run());
    }
    if std::env::args_os().skip(1).eq(["--migration-preflight"]) {
        std::process::exit(wumode_core::migration::preflight::run());
    }
    if std::env::args_os().skip(1).eq(["--task-evidence"]) {
        std::process::exit(proposal::submit_evidence());
    }
    let info = std::env::args_os().skip(1).eq(["--local-client-info"]);
    let attach = match std::env::args_os()
        .nth(1)
        .and_then(|arg| arg.into_string().ok())
        .as_deref()
    {
        Some("--attach-task") => Some(false),
        Some("--attach-recovery") => Some(true),
        _ => None,
    };
    let task_host = std::env::args_os()
        .skip(1)
        .eq(["--desktop-schedule-client"])
        || std::env::args_os().skip(1).eq(["--recover-task"]);
    if info || task_host || attach.is_some() || !cfg!(debug_assertions) || cfg!(feature = "smoke") {
        use wumode_core::distribution;
        let runtime = tauri::webview_version().ok().filter(|v| !v.is_empty());
        let status = distribution::inspect(PIN);
        if info || task_host || attach.is_some() {
            let trusted = cfg!(debug_assertions)
                || (crate::product_enabled() && status == distribution::Status::Verified);
            let reason = if !trusted {
                "distribution"
            } else if runtime.is_none() {
                "webview"
            } else {
                match wumode_core::tools::proposal::task_client_status() {
                    "verified" => "ready",
                    failure => failure,
                }
            };
            let ready = reason == "ready";
            if info {
                use std::io::Write;
                let mut out = std::io::stdout().lock();
                let _ = writeln!(
                    out,
                    r#"{{"protocol":1,"ready":{ready},"reason":"{reason}","actions":["submit","status","cancel","recover"]}}"#
                );
                let _ = out.flush();
                std::process::exit(if ready { 0 } else { 45 });
            }
            if !ready {
                std::process::exit(45);
            }
            if let Some(recover) = attach {
                let pid = std::env::args_os()
                    .nth(2)
                    .and_then(|arg| arg.to_str()?.parse::<u32>().ok());
                let Some(pid) = pid.filter(|p| *p > 0 && std::env::args_os().len() == 3) else {
                    std::process::exit(2)
                };
                std::process::exit(wumode_core::client::task::attach(pid, recover));
            }
        }
        if runtime.is_none() {
            rfd::MessageDialog::new().set_title("WuMode · 缺少 WebView2 / WebView2 missing")
              .set_description("请安装或修复 Microsoft Edge WebView2 Runtime (x64) 后重新打开。离线时请在其他设备下载 Evergreen Standalone Installer。\nInstall or repair Microsoft Edge WebView2 Runtime (x64), then reopen WuMode.\nhttps://developer.microsoft.com/microsoft-edge/webview2/")
              .show();
            std::process::exit(20);
        }
        let _ = VERIFIED.set(status == distribution::Status::Verified);
    }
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
    let mut context = tauri::generate_context!();
    if product_enabled() && std::env::args_os().skip(1).eq(["--workspace-cleanup"]) {
        context.config_mut().app.windows.clear();
    }
    #[cfg(feature = "smoke")]
    let context = {
        // A disposable test must never restore a user's interactive preview
        // or a different worktree's test while checking hidden sampling.
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut path = DefaultHasher::new();
        env!("CARGO_MANIFEST_DIR").hash(&mut path);
        let mut context = context;
        context
            .config_mut()
            .identifier
            .push_str(&format!(".smoke-{:x}", path.finish()));
        context
    };
    let result = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| show(app)))
        .setup(move |app| {
            #[cfg(feature = "smoke")]
            let tmp = tempfile::tempdir()?;
            #[cfg(feature = "smoke")]
            let dir = smoke::directory(&tmp).map_err(std::io::Error::other)?;
            #[cfg(not(feature = "smoke"))]
            let dir = app.path().app_local_data_dir()?;
            wumode_core::names::migrate_app_data(&dir).map_err(std::io::Error::other)?;
            std::fs::create_dir_all(&dir)?;
            // Hold a shared startup gate until the app exits. The MSI coordinator
            // takes exclusive ownership before inspecting pending work. A lost
            // installer reply leaves a durable marker for explicit reconciliation.
            #[cfg(not(feature="smoke"))]
            {
                use std::os::windows::fs::OpenOptionsExt;
                let gate=std::fs::File::options().read(true).write(true).create(true)
                    .truncate(false).share_mode(3).open(dir.join("update.lock"));
                if gate.is_err() || dir.join("update.pending").try_exists().unwrap_or(true) {
                    rfd::MessageDialog::new()
                        .set_title(crate::language::text("WuMode · 更新尚未结束"))
                        .set_description(crate::language::text("请等待安装结束。若更新曾中断，请先使用原更新记录核对安装状态和待处理工作。"))
                        .show();
                    return Err(std::io::Error::other("update pending").into());
                }
                app.manage(gate?);
            }
            let cleanup = recover_for_startup(&dir).map_err(std::io::Error::other)?;
            if task_host && std::env::args_os().skip(1).eq(["--recover-task"]) {
                std::process::exit(wumode_core::client::task::recover(&dir));
            }
            app.manage(Arc::new(choices::Index::default()));
            app.manage(Arc::new(choices::DetailIndex::default()));
            app.manage(Arc::new(Desktop::local(dir)));
            if product_enabled() && std::env::args_os().skip(1).eq(["--workspace-cleanup"]) {
                let desktop = app.state::<Arc<Desktop>>().inner().clone();
                let handle = app.handle().clone();
                std::thread::spawn(move || {
                    let result = worktree_patrol::headless::serve(desktop);
                    handle.exit(if result.is_ok() { 0 } else { 1 });
                });
                return Ok(());
            }
            app.state::<Arc<Desktop>>().inner().maintain_inventory(cleanup);
            if crate::product_enabled() && (std::env::args_os().len() == 1 || std::env::args_os().skip(1).eq(["--settings"])) {
                let weak=Arc::downgrade(app.state::<Arc<Desktop>>().inner());
                std::thread::spawn(move||{
                  let mut receiver=model_settings::assistant::Receiver::default();
                  while let Some(state)=weak.upgrade(){
                    let active=||state.job.lock().is_ok_and(|j|!j.paused&&!j.quitting);
                    receiver.allow_development(active() && RECEIVER_CHECK.get() == Some(&"verified"));
                    if active(){let _=receiver.tick(&state.dir,active);}
                    drop(state);
                    std::thread::sleep(std::time::Duration::from_secs(8));
                  }
                });
                let weak=Arc::downgrade(app.state::<Arc<Desktop>>().inner());
                std::thread::spawn(move||{
                    while let Some(state)=weak.upgrade(){
                        sync_monitor_binding(&state);
                        drop(state);
                        std::thread::sleep(std::time::Duration::from_secs(1));
                    }
                });
                proposal::finish_timer(app.handle().clone());
                cleanup::removal::timer(app.handle().clone());
                reports::timer(app.handle().clone(),app.state::<Arc<Desktop>>().inner().clone());
            }
            if crate::product_enabled() && std::env::args_os().skip(1).eq(["--local-service"]) {
                service::listen(app.state::<Arc<Desktop>>().inner().clone());
            }
            let local = Arc::downgrade(app.state::<Arc<Desktop>>().inner());
            std::thread::spawn(move || {
                use wumode_core::client::summary;
                summary::serve(|| Some(summary::reading(&local.upgrade()?.monitor)));
            });
            // Only a native launcher may select a scoped plan, never the WebView.
            let receiver_check = if !crate::product_enabled() || !distribution_ready() {
                "distribution"
            } else {
                wumode_core::tools::proposal::task_client_status()
            };
            let _ = RECEIVER_CHECK.set(receiver_check);
            if receiver_check == "verified" {
                proposal::listen_schedule(app.state::<Arc<Desktop>>().inner().clone(), app.handle().clone());
            }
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
            } else if task_host
                && std::env::args_os()
                    .skip(1)
                    .eq(["--desktop-schedule-client"])
            {
                proposal::serve_schedule(app.state::<Arc<Desktop>>().inner().clone(), None);
            } else if cfg!(debug_assertions) && std::env::args_os().skip(1).eq(["--check-handoff"])
            {
                let d = app.state::<Arc<Desktop>>().inner().clone();
                d.job.lock().unwrap().handoff_check = Some(Observation::Checking);
                std::thread::spawn(move || {
                    use std::io::Read;
                    let mut b = Vec::new();
                    let observed = if std::io::stdin().take(1537).read_to_end(&mut b).is_ok() {
                        wumode_core::tools::bridge::observe_handoff(&b)
                    } else {
                        Observation::Unavailable
                    };
                    let mut j = d.job.lock().unwrap();
                    j.handoff_check = Some(observed);
                    j.sequence += 1;
                });
            } else if cfg!(debug_assertions) && std::env::args_os().any(|a| a == "--check-active") {
                let d = app.state::<Arc<Desktop>>().inner().clone();
                let epoch = {
                    let mut job = d.job.lock().unwrap();
                    job.inspecting = true;
                    job.startup_check = Some(Observation::Checking);
                    job.binding_epoch
                };
                std::thread::spawn(move || {
                    use std::io::Read;
                    let mut b = Vec::new();
                    let binding = if std::io::stdin().take(1025).read_to_end(&mut b).is_ok() {
                        wumode_core::tools::bridge::Binding::parse(&b).ok()
                    } else {
                        None
                    };
                    let (observed, pairing) = binding
                        .as_ref()
                        .map_or((Observation::Unavailable, None), |b| b.inspect());
                    let mut j = d.job.lock().unwrap();
                    j.binding = binding;
                    j.finish_inspection(epoch, (observed, pairing));
                });
            }
            let item = |id, text| MenuItem::with_id(app, id, text, true, None::<&str>);
            let open = item("open", "打开 WuMode / Open WuMode")?;
            let patrol = item("patrol", "自动巡检与空间提醒")?;
            let scan_folder = item("scan", "选择目录盘点（仅文件属性）…")?;
            let pause = item("pause", "暂停新任务")?;
            let stop_turn = item("stop_turn", "停止本次受托任务")?;
            let cancel = item("cancel", "取消当前扫描")?;
            let stop_monitor = item("stop_monitor", "停止系统监控")?;
            let quit = item("exit", "退出 WuMode / Quit WuMode")?;
            let menu = Menu::with_items(
                app,
                &[
                    &open,
                    &scan_folder,
                    &patrol,
                    &stop_monitor,
                    &pause,
                    &cancel,
                    &stop_turn,
                    &quit,
                ],
            )?;
            app.manage(menu.clone());
            TrayIconBuilder::with_id("wumode")
                .tooltip("WuMode")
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
                .on_menu_event(move |app, event| {
                    let action = event.id().as_ref();
                    tray_action(app, action);
                    if action == "pause" {
                        let paused = app.state::<Arc<Desktop>>().job.lock().unwrap().paused;
                        let _ = pause.set_text(language::text(if paused { "恢复新任务" } else { "暂停新任务" }));
                    }
                })
                .build(app)?;
            #[cfg(feature = "smoke")]
            smoke::start(app.handle().clone(), tmp);
            Ok(())
        })
        .on_page_load(|view, payload| {
            // A navigation can discard the old renderer before pagehide IPC.
            // Never let a replacement document inherit a monitoring grant.
            if view.label() == "main"
                && matches!(payload.event(), tauri::webview::PageLoadEvent::Started)
                && let Some(state) = view.try_state::<Arc<Desktop>>()
            {
                let _ = revoke_local(&state, None);
            }
        })
        .on_window_event(|w, event| {
            if w.label() != "main" {
                return;
            }
            if matches!(event, tauri::WindowEvent::Destroyed)
                && let Some(state) = w.try_state::<Arc<Desktop>>()
            {
                let _ = revoke_local(&state, None);
            }
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                if let Some(state) = w.try_state::<Arc<Desktop>>() {
                    state.local_task.stop();
                }
                if let Some(state) = w.try_state::<Arc<Desktop>>() {
                    state.processes.clear();
                    state.resident.clear();
                    state.docker.clear();
                    state.activity.stop();
                    state.explain.clear();
                    state.editor.clear();
                }
                if w.hide().is_ok()
                    && let Some(state) = w.try_state::<Arc<Desktop>>()
                {
                    sample_hidden(&state)
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            language::set_deck_language,
            preview_update,
            install::install_update,
            update_drain,
            optional_versions,
            access_status,
            owner_access::open_workspace_access,
            local_models,
            project_browser::project_browser,
            assistant_boards, assistant_pause, assistant_connection, mobile_development, development_history,
            project_link::hub_projects,
            project_link::workspace_access,
            show_tray_menu, codex_available, dsh_available, agy_available, grok_available, codebuddy_available, ai_catalog, model_settings_read,
            model_settings_impact,
            model_settings_update,
            invalidate_binding,
            recheck_binding,
            revoke_monitor,
            open_wumode_repository,
            quit_desktop,
            processes::read_processes,
            processes::process_action,
            processes::close_processes,
            resident::read_models,
            resident::close_models,
            model_review::model_review,
            model_review::model_publishers,
            edits::local_edits,
            local_task::local_task,
            local_task::end_local_task,
            edits::close_editor,
            explain::ticket_review,
            explain::explain_local,
            explain::space_panel,
            explain::explain_space,
            cleanup::space_preview,
            explain::close_explanation,
            activity::start_activity,
            activity::stop_activity,
            activity::sample_activity,
            activity::activity_history,
            docker::read_docker,
            docker::close_docker,
            docker::quick_docker,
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
            map_file,
            duplicates::check_duplicates,
            duplicates::duplicate_progress,
            duplicates::duplicate_result,
            space_map,
            directory_changes, reports::patrol_files,
            cleanup::cleanup_discard,
            cleanup::cleanup_operation,
            cleanup::cleanup_records,
            cleanup::file_preference,
            cleanup::weight_action,
            cleanup::completed_estimate,
            cleanup::completed_dependencies,
            cleanup::checkout_status,
            cleanup::removal::checkout_removal,
            cleanup::local_delivery,
            cleanup::completed_tree,
            cleanup::remote_delivery,
            cleanup::cleanup_pick,
            cleanup::cleanup_probe,
            cleanup::cleanup_hold,
            vault::open_index_folder,
            vault::locate,
            folders,
            proposal::recent_tasks,
            proposal::auto_finish,
            proposal::selected_answer,
            pick_scan,
            reports::patrol,
            worktree_patrol::worktree_patrol,
            worktree_patrol::worktree_manager,
            startup::login_target, startup::login_entry,
            startup::uri_entry,
            service::local_status,
            projects::project_index,
            choices::scan_choices,
            choices::discover,
            choices::agent_usage,
            choices::group_detail,
            choices::use_groups,
            choices::list_disks,
            choices::scan_disks,
            choices::batch_models,
            choices::scan_choice,
            cancel,
            diagnostics::inspect_install,
            diagnostics::tool_instances,
            diagnostics::agy_usage,
            overview::workspace_read,
            overview::decisions::decision_read,
            overview::decisions::decision_mark,
            overview::decisions::decision_open,
            meter::token_meter,
            overview::workspace_viewed,
            overview::workspace_open_pr,
            overview::workspace_board,
            overview::workspace_task,
            diagnostics::selected_capacity,
            cleanup::quick_inventory,
            cleanup::batch::quick_sources,
            cleanup::batch::quick_outputs,
            cleanup::batch::quick_tree,
            cleanup::batch::quick_local_trees,
            choices::scan_suggestions,
            applications::cache_preview,
            applications::cache_apply,
            applications::clear_installed,
            start_local,
            read_local,
            refresh_services,
            system_timeline,
            clear_monitor_history,
            local_residents,
            explain_cpu,
            cancel_cpu,
            desktop_tree,
            stop_local
        ])
        .build(context);
    if let Ok(app) = result {
        app.run(|_, event| {
            // Losing the last window leaves the tray and existing jobs alive.
            // Explicit app.exit(code) still exits, including smoke failures.
            if let tauri::RunEvent::ExitRequested {
                code: None, api, ..
            } = event
            {
                api.prevent_exit();
            }
        });
    } else {
        rfd::MessageDialog::new()
            .set_title("WuMode 无法启动 / Startup failed")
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
