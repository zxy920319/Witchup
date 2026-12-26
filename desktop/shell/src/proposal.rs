use super::*;
pub mod batch;
use std::io::Read;
use wumode_core::delegation::Capability;
use wumode_core::tools::proposal::{Controls, Phase, Preview, Review};

#[derive(Clone, Serialize)]
struct Activity {
    number: u64,
    at_ms: Option<u64>,
    phase: Phase,
}
impl Activity {
    fn new(number: u64, phase: Phase) -> Self {
        let at_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()
            .and_then(|d| d.as_millis().try_into().ok());
        Self {
            number,
            at_ms,
            phase,
        }
    }
}
#[derive(Clone, Serialize)]
pub struct Card {
    pub phase: Phase,
    activity: std::collections::VecDeque<Activity>,
    project: String,
    ticket: String,
    execution: String,
    preview: Option<Preview>,
    request: String,
    revision: i64,
    codex: bool,
    native: bool,
    agy: bool,
    dsh_api: bool,
    linked: bool,
    answer: Option<String>,
    prompt: Option<String>,
    text_task: bool,
    #[serde(skip)]
    change_approved: bool,
    #[serde(skip)]
    approved: bool,
    #[serde(skip)]
    cancelled: bool,
    #[serde(skip)]
    plan: Option<Arc<[u8]>>,
}
impl Card {
    pub(super) fn invalidate_display(&mut self) {
        if let Some(preview) = self.preview.as_mut()
            && preview.refresh_display().is_err()
        {
            self.preview = None;
        }
    }

    // Keep approval material and not-yet-reconciled results out of IPC,
    // including the first snapshot after a renderer restart.
    pub(super) fn for_view(&self) -> Self {
        let mut view = self.clone();
        if !matches!(self.phase, Phase::Review | Phase::ChangeReview)
            || self.cancelled
            || !self.preview.as_ref().is_some_and(Preview::live)
        {
            view.preview = None;
        }
        if self.phase != Phase::Review || view.preview.is_none() {
            view.prompt = None;
        }
        if self.phase != Phase::Proposed
            || !self.native
            || self.cancelled
            || !self.approved
            || self.answer.is_none()
            || self.execution.is_empty()
        {
            view.linked = false;
            view.answer = None;
        }
        view
    }

    #[cfg(feature = "smoke")]
    pub(super) fn activity_fixture() -> Self {
        let mut card = Self::new();
        card.ticket = "DEMO-1".into();
        card.request = "fixture".into();
        card.execution = "demo-run".into();
        for phase in [
            Phase::Review,
            Phase::Starting,
            Phase::Running,
            Phase::Running,
            Phase::Stopping,
            Phase::Unknown,
        ] {
            card.transition(phase);
        }
        card
    }
    fn new() -> Self {
        Self {
            phase: Phase::Checking,
            activity: std::collections::VecDeque::from([Activity::new(1, Phase::Checking)]),
            project: String::new(),
            ticket: String::new(),
            execution: String::new(),
            preview: None,
            request: String::new(),
            revision: 0,
            codex: false,
            native: false,
            agy: false,
            dsh_api: false,
            linked: false,
            answer: None,
            prompt: None,
            text_task: false,
            change_approved: false,
            approved: false,
            cancelled: false,
            plan: None,
        }
    }
    // Keep an observation history on this card, independent of WebView polling.
    // The durable execution ledger remains the authority for decisions.
    fn transition(&mut self, phase: Phase) {
        if self.phase == phase {
            return;
        }
        self.phase = phase;
        if phase == Phase::ChangeReview
            && let Some(preview) = self.preview.as_mut()
        {
            preview.for_change();
        }
        if phase != Phase::Review {
            self.prompt = None;
        }
        let number = self.activity.back().map_or(1, |last| last.number + 1);
        if self.activity.len() >= 32 {
            self.activity.pop_front();
        }
        self.activity.push_back(Activity::new(number, phase));
    }
    #[cfg(feature = "smoke")]
    pub(super) fn native_fixture(&self) -> Option<(&'static str, bool)> {
        self.native.then_some((
            if self.codex {
                "codex"
            } else if self.agy {
                "agy"
            } else if self.dsh_api {
                "dsh_api"
            } else {
                "dsh"
            },
            self.linked
                && self.answer.as_deref().is_some_and(|s| {
                    if self.text_task {
                        !s.trim().is_empty()
                    } else {
                        s == "42"
                    }
                }),
        ))
    }
    fn attach_answer(
        &mut self,
        execution: &str,
        request: &str,
        linked: bool,
        value: String,
    ) -> bool {
        if self.phase != Phase::Reconciling
            || !self.native
            || !self.approved
            || self.cancelled
            || execution.is_empty()
            || request.is_empty()
            || self.execution != execution
            || self.request != request
            || self.answer.is_some()
        {
            return false;
        }
        self.linked = linked;
        self.answer = Some(value);
        true
    }
    fn approve(&mut self, request: &str) -> bool {
        if self.phase != Phase::Review
            || self.cancelled
            || self.approved
            || self.request != request
            || request.is_empty()
        {
            return false;
        }
        self.approved = true;
        self.transition(Phase::Starting);
        true
    }
    fn approve_change(&mut self, request: &str) -> bool {
        if self.phase != Phase::ChangeReview
            || self.native
            || !self.codex
            || !self.approved
            || self.change_approved
            || self.cancelled
            || request.is_empty()
            || request != self.request
        {
            return false;
        }
        self.change_approved = true;
        self.transition(Phase::Applying);
        true
    }
    fn stop(&mut self) -> bool {
        if self.phase.finished()
            || matches!(self.phase, Phase::Reconciling | Phase::Applying)
            || self.cancelled
        {
            return false;
        }
        self.cancelled = true;
        self.transition(Phase::Stopping);
        true
    }
}
impl Job {
    pub fn delegated(&self) -> bool {
        self.batch.iter().any(batch::Slot::busy)
            || self.card.as_ref().is_some_and(|c| !c.phase.finished())
    }
    pub fn stop_proposal(&mut self) {
        for slot in &mut self.batch {
            slot.stop()
        }
        self.sequence += 1;
        if self.card.as_mut().is_some_and(Card::stop) {
            self.sequence += 1;
        }
    }
}
impl Controls for Desktop {
    fn display(&self, phase: Phase) {
        let mut job = self.job.lock().unwrap();
        if let Some(c) = job.card.as_mut() {
            if !c.cancelled || phase.finished() || phase == Phase::Reconciling {
                c.transition(phase)
            }
            job.sequence += 1
        }
    }
    fn review(&self, review: Review) {
        let mut j = self.job.lock().unwrap();
        if !j.quitting
            && let Some(c) = j.card.as_mut()
            && !c.cancelled
        {
            c.transition(Phase::Review);
            c.project = review.project;
            c.text_task = review.prompt.is_some();
            c.prompt = review.prompt;
            c.ticket = review.ticket;
            c.execution = review.execution;
            c.request = review.request;
            c.revision = review.revision;
            let capability = review.capability;
            c.preview = Some(review.preview);
            c.codex = matches!(
                capability,
                Capability::CodexFilterChange
                    | Capability::CodexNativeCheck
                    | Capability::CodexText
            );
            c.dsh_api = matches!(capability, Capability::DshApiCheck | Capability::DshApiText);
            c.agy = matches!(capability, Capability::AgyNativeCheck | Capability::AgyText);
            c.native = c.text_task
                || matches!(
                    capability,
                    Capability::CodexNativeCheck
                        | Capability::DshNativeCheck
                        | Capability::DshApiCheck
                        | Capability::AgyNativeCheck
                );
            j.sequence += 1
        }
    }
    fn answer(&self, execution: &str, request: &str, linked: bool, value: String) {
        let mut j = self.job.lock().unwrap();
        if !j.quitting
            && let Some(c) = j.card.as_mut()
            && c.preview.as_ref().is_some_and(Preview::live)
            && c.attach_answer(execution, request, linked, value)
        {
            j.sequence += 1;
        }
    }
    fn approved(&self) -> bool {
        self.job
            .lock()
            .unwrap()
            .card
            .as_ref()
            .is_some_and(|c| c.approved)
    }
    fn change_approved(&self) -> bool {
        let j = self.job.lock().unwrap();
        !j.quitting
            && !j.paused
            && j.card
                .as_ref()
                .is_some_and(|c| c.change_approved && !c.cancelled)
    }
    fn cancelled(&self) -> bool {
        let j = self.job.lock().unwrap();
        j.quitting || j.card.as_ref().is_none_or(|c| c.cancelled)
    }
}
pub fn load_schedule(d: Arc<Desktop>) {
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let schedule = std::io::stdin()
            .take(6402)
            .read_to_end(&mut bytes)
            .ok()
            .and_then(|_| wumode_core::tools::proposal::Schedule::parse(&bytes).ok());
        let mut job = d.job.lock().unwrap();
        job.binding_event = None;
        job.schedule_error = schedule.is_none();
        job.schedule = schedule;
        job.sequence += 1;
    });
}
fn can_schedule(job: &Job, request: &str) -> bool {
    !job.paused
        && !job.draining()
        && !job.quitting
        && !job.pairing_busy
        && job.card.is_none()
        && job.schedule.as_ref().is_some_and(|s| s.request == request)
}
/// Only the launcher supplies a plan. The short-lived peer can select an
/// action but cannot replace the plan, pair a device or approve a tool.
pub fn listen_schedule(d: Arc<Desktop>, app: AppHandle) {
    std::thread::spawn(move || {
        let _ = wumode_core::client::task::listen(
            &d.dir,
            |plan, reply| {
                show(&app);
                serve_schedule(d.clone(), Some((plan, reply)));
            },
            |recover| {
                d.job.lock().is_ok_and(|j| {
                    !j.quitting
                        && !j.client_revoked
                        && !j.draining()
                        && (!recover || !j.delegated())
                })
            },
        );
    });
}

pub fn serve_schedule(
    d: Arc<Desktop>,
    attached: Option<(
        wumode_core::tools::proposal::Schedule,
        wumode_core::client::task::LaunchReply,
    )>,
) {
    use wumode_core::{
        client::task::{self, Action},
        tools::proposal::Schedule,
    };
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let (schedule, reply) = if let Some((plan, reply)) = attached {
            (Some(plan), Some(reply))
        } else {
            (
                std::io::stdin()
                    .take(6402)
                    .read_to_end(&mut bytes)
                    .ok()
                    .and_then(|_| Schedule::parse(&bytes).ok())
                    .filter(|s| s.origin.is_none()),
                None,
            )
        };
        let Some(plan) = schedule else {
            let mut j = d.job.lock().unwrap();
            j.schedule_error = true;
            j.sequence += 1;
            return;
        };
        let mut pending = Some(plan.clone());
        let served = task::serve(&plan, reply, |action| {
            let mut j = d.job.lock().map_err(|_| "unknown")?;
            if j.quitting || j.client_revoked {
                return Err("denied");
            }
            if let Some(card) = j
                .card
                .as_mut()
                .filter(|card| card.execution == plan.execution)
            {
                if pending.is_some() || card.request != plan.request || card.project != plan.project
                {
                    return Err("denied");
                }
                let changed = matches!(action, Action::Cancel) && card.stop();
                let progress = task::Progress {
                    phase: card.phase,
                    answer_available: card.phase == Phase::Proposed
                        && card.for_view().answer.is_some(),
                    events: card
                        .activity
                        .iter()
                        .map(|a| (a.number, a.at_ms, a.phase))
                        .collect(),
                };
                if changed {
                    j.sequence += 1
                }
                return Ok(progress);
            }
            if pending.is_none() {
                return Err("expired");
            }
            match action {
                Action::Status => return Ok(Phase::Waiting.into()),
                Action::Cancel => {
                    pending = None;
                    return Ok(Phase::Stopped.into());
                }
                Action::Submit => {}
            }
            if j.paused
                || j.draining()
                || j.card.as_ref().is_some_and(|card| {
                    matches!(
                        card.phase,
                        Phase::StoppedPending | Phase::Unknown | Phase::Proposed
                    )
                })
                || j.pairing_busy
                || j.grant.is_some()
                || j.delegated()
                || j.schedule.is_some()
            {
                return Err("busy");
            }
            let selected = pending.take().ok_or("unknown")?;
            let bytes = selected.into_plan().map_err(|_| "denied")?;
            let mut card = Card::new();
            card.project = plan.project.clone();
            card.ticket = plan.ticket.clone();
            card.request = plan.request.clone();
            card.execution = plan.execution.clone();
            j.card = Some(card);
            j.sequence += 1;
            drop(j);
            launch_plan(d.clone(), bytes);
            Ok(Phase::Checking.into())
        });
        if served.is_err() {
            let mut j = d.job.lock().unwrap();
            j.schedule_error = true;
            j.sequence += 1;
        }
    });
}
#[derive(Clone, Copy, Serialize)]
pub(super) struct BindingEvent {
    state: &'static str,
    at: u64,
}
impl BindingEvent {
    fn new(state: &'static str) -> Self {
        Self {
            state,
            at: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
        }
    }
}
#[tauri::command]
pub async fn probe_local(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    request: String,
) -> Result<bool, String> {
    check_binding(state, window, request, false).await
}
#[tauri::command]
pub async fn disconnect_local(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    request: String,
) -> Result<bool, String> {
    check_binding(state, window, request, true).await
}
async fn check_binding(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    request: String,
    revoke: bool,
) -> Result<bool, String> {
    if window.label() != "main" || !window.is_visible().unwrap_or(false) {
        return Ok(false);
    }
    let schedule = {
        let mut job = state.job.lock().unwrap();
        if !can_schedule(&job, &request) {
            return Ok(false);
        }
        let s = job.schedule.clone().unwrap();
        if !s.paired_locally || s.origin.is_none() {
            return Ok(false);
        }
        job.pairing_busy = true;
        job.sequence += 1;
        s
    };
    let d = state.inner().clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        let detail=if revoke {"仅撤销尚未派发的本次授权。断开后须新建执行。本机加密记录保留，不影响运行中的任务。"}else{"仅向此 Hub 发送本次计划的身份、能力与摘要以核对绑定。不发送任务正文，不申请租约或派发。"};
        let message = format!(
            "Hub  {}\n项目  {}\n设备  {}\n执行  {}\n{detail}",
            schedule.origin.as_deref().unwrap_or_default(), schedule.project, schedule.device, schedule.execution
        );
        let live = || {
            if !window.is_visible().unwrap_or(false) {return false;}
            let job = d.job.lock().unwrap();
            job.pairing_busy && !job.quitting && !job.paused && job.schedule.as_ref().is_some_and(|s|s.request==schedule.request)
        };
        if rfd::MessageDialog::new().set_parent(&window)
            .set_title(crate::language::text(if revoke {"断开本次配对？"} else {"只读核对 Hub 绑定？"}))
            .set_description(crate::language::text(message))
            .set_buttons(rfd::MessageButtons::OkCancel)
            .show() != rfd::MessageDialogResult::Ok || !live()
        {
            return Ok(false);
        }
        if revoke {
            schedule.disconnect(live).map_err(|_| "未确认断开，请到 Hub 核对授权状态。".to_owned())?;
        }else{
            schedule.probe(live).map_err(|_|"未确认 Hub 绑定。".to_owned())?;
            if !live(){return Ok(false)}
        }
        Ok(true)
    }).await.unwrap_or_else(|_| Err("操作中断，请到 Hub 核对授权状态。".into()));
    let mut job = state.job.lock().unwrap();
    job.pairing_busy = false;
    if job.schedule.as_ref().is_some_and(|s| s.request == request) {
        match &result {
            Ok(true) if revoke => {
                job.schedule = None;
                job.binding_event = Some(BindingEvent::new("revoked"));
            }
            Ok(true) if !job.paused && !job.quitting => {
                job.binding_event = Some(BindingEvent::new("confirmed"))
            }
            Ok(true) => {
                return {
                    job.sequence += 1;
                    Ok(false)
                };
            }
            Err(_) => {
                job.binding_event = Some(BindingEvent::new("unconfirmed"));
                if revoke {
                    job.schedule.as_mut().unwrap().paired_locally = false;
                }
            }
            Ok(false) => {}
        }
    }
    job.sequence += 1;
    result
}
#[tauri::command]
pub async fn pair_local(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    request: String,
    restore: Option<bool>,
) -> Result<bool, String> {
    if window.label() != "main" || !window.is_visible().unwrap_or(false) {
        return Ok(false);
    }
    let schedule = {
        let mut job = state.job.lock().unwrap();
        if !can_schedule(&job, &request) {
            return Ok(false);
        }
        let s = job.schedule.clone().unwrap();
        if s.ready() {
            return Ok(false);
        }
        job.pairing_busy = true;
        job.sequence += 1;
        s
    };
    let d = state.inner().clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        let restore = restore == Some(true);
        let detail = if restore {
            "仅通过 Client 核对本机已有配对。连接时须由 Hub 复核设备，不恢复旧授权。"
        } else {
            "仅为本次执行创建独立的本机配对。已有绑定不会被替换。"
        };
        let message = format!(
            "Hub  {}\n项目  {}\n设备  {}\n执行  {}\n{detail}",
            schedule.origin.as_deref().unwrap_or_default(),
            schedule.project,
            schedule.device,
            schedule.execution
        );
        let live = || {
            if !window.is_visible().unwrap_or(false) {
                return false;
            }
            let job = d.job.lock().unwrap();
            job.pairing_busy
                && !job.quitting
                && !job.paused
                && job
                    .schedule
                    .as_ref()
                    .is_some_and(|s| s.request == schedule.request)
        };
        let Some(fingerprint) = schedule
            .pair(
                restore,
                || {
                    rfd::MessageDialog::new().set_parent(&window)
                        .set_title(crate::language::text("核对本机配对"))
                        .set_description(crate::language::text(message))
                        .set_buttons(rfd::MessageButtons::OkCancel)
                        .show()
                        == rfd::MessageDialogResult::Ok
                },
                live,
            )
            .map_err(|_| {
                "无法核对配对，请检查 Client、来源与当前 Windows 用户，必要时重新认证。".to_owned()
            })?
        else {
            return Ok(false);
        };
        rfd::MessageDialog::new().set_parent(&window)
            .set_title(crate::language::text("等待所有者确认"))
            .set_description(crate::language::text(format!(
                "请在 Hub 独立核对本次配对指纹，确认后再请求调度。\n{fingerprint}"
            )))
            .show();
        Ok(live())
    })
    .await
    .unwrap_or_else(|_| Err("配对中断".into()));
    let mut job = state.job.lock().unwrap();
    job.pairing_busy = false;
    if matches!(result, Ok(true))
        && let Some(s) = job.schedule.as_mut()
        && s.request == request
    {
        s.paired_locally = true;
        job.binding_event = None;
    }
    job.sequence += 1;
    result
}
#[tauri::command]
pub fn dispatch(state: State<Arc<Desktop>>, window: tauri::WebviewWindow, request: String) -> bool {
    if window.label() != "main" || !window.is_visible().unwrap_or(false) {
        return false;
    }
    let d = state.inner().clone();
    let plan = {
        let mut job = d.job.lock().unwrap();
        if !can_schedule(&job, &request) || !job.schedule.as_ref().is_some_and(|s| s.ready()) {
            return false;
        }
        let Ok(plan) = job.schedule.take().unwrap().into_plan() else {
            return false;
        };
        job.binding_event = None;
        job.card = Some(Card::new());
        job.sequence += 1;
        plan
    };
    launch_plan(d, plan);
    true
}
fn launch_plan(d: Arc<Desktop>, plan: Arc<[u8]>) {
    std::thread::spawn(move || {
        let phase =
            wumode_core::tools::proposal::run(&d.dir, &plan, &*d, None).unwrap_or(Phase::Unknown);
        if phase == Phase::StoppedPending
            && let Some(card) = d.job.lock().unwrap().card.as_mut()
        {
            card.plan = Some(plan)
        }
        d.display(phase);
    });
}
pub fn start(d: Arc<Desktop>, input: Option<wumode_core::tools::proposal::LocalInput>) {
    d.job.lock().unwrap().card = Some(Card::new());
    std::thread::spawn(move || {
        let (send, recv) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            if std::io::stdin().take(6145).read_to_end(&mut bytes).is_ok() {
                let _ = send.send(bytes);
            }
        });
        let phase = recv
            .recv_timeout(std::time::Duration::from_secs(5))
            .ok()
            .and_then(|bytes| {
                let phase = wumode_core::tools::proposal::run(&d.dir, &bytes, &*d, input).ok()?;
                if phase == Phase::StoppedPending
                    && let Some(card) = d.job.lock().unwrap().card.as_mut()
                {
                    card.plan = Some(bytes.into())
                }
                Some(phase)
            })
            .unwrap_or(Phase::Unknown);
        d.display(phase);
    });
}
#[tauri::command]
pub fn recent_tasks(
    state: State<Arc<Desktop>>,
    window: tauri::WebviewWindow,
) -> Result<Vec<wumode_core::tools::proposal::TaskRow>, String> {
    if window.label() != "main"
        || !window.is_visible().unwrap_or(false)
        || state.job.lock().unwrap().quitting
    {
        return Err("unavailable".into());
    }
    wumode_core::tools::proposal::recent(&state.dir).map_err(|_| "unavailable".to_owned())
}
#[tauri::command]
pub fn selected_answer(
    cursor: [u8; 16],
    state: State<Arc<Desktop>>,
    window: tauri::WebviewWindow,
) -> Result<wumode_core::tools::proposal::Saved, String> {
    if window.label() != "main"
        || !window.is_visible().unwrap_or(false)
        || state.job.lock().unwrap().quitting
    {
        return Err("unavailable".into());
    }
    wumode_core::tools::proposal::selected(&state.dir, cursor)
        .map_err(|_| "unavailable".to_owned())
}
#[tauri::command]
pub async fn latest_answer(
    before: Option<[u8; 16]>,
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
) -> Result<Option<wumode_core::tools::proposal::Saved>, String> {
    if window.label() != "main"
        || !window.is_visible().unwrap_or(false)
        || state.job.lock().unwrap().quitting
    {
        return Err("unavailable".into());
    }
    let d = state.inner().clone();
    let saved = tauri::async_runtime::spawn_blocking(move || {
        wumode_core::tools::proposal::latest(&d.dir, before)
    })
    .await
    .map_err(|_| "unavailable")?
    .map_err(|_| "unavailable")?;
    if !window.is_visible().unwrap_or(false) || state.job.lock().unwrap().quitting {
        return Err("unavailable".into());
    }
    Ok(saved)
}
#[tauri::command]
pub fn sync_stop(
    state: State<Arc<Desktop>>,
    window: tauri::WebviewWindow,
    request: String,
) -> bool {
    if window.label() != "main" || !window.is_visible().unwrap_or(false) {
        return false;
    }
    let d = state.inner().clone();
    let plan = {
        let mut job = d.job.lock().unwrap();
        if job.quitting {
            return false;
        }
        let Some(card) = job.card.as_mut() else {
            return false;
        };
        if card.phase != Phase::StoppedPending || card.request != request || request.is_empty() {
            return false;
        }
        let Some(plan) = card.plan.clone() else {
            return false;
        };
        card.transition(Phase::Reconciling);
        job.sequence += 1;
        plan
    };
    std::thread::spawn(move || {
        let phase = wumode_core::tools::proposal::sync_stop(&d.dir, &plan)
            .unwrap_or(Phase::StoppedPending);
        d.display(phase);
    });
    true
}
#[tauri::command]
pub fn approve_proposal(
    state: State<Arc<Desktop>>,
    window: tauri::WebviewWindow,
    request: String,
    proof: String,
) -> bool {
    if window.label() != "main" || !window.is_visible().unwrap_or(false) {
        return false;
    }
    let mut j = state.job.lock().unwrap();
    if j.paused
        || j.quitting
        || !j.card.as_mut().is_some_and(|c| {
            c.preview.as_ref().is_some_and(|p| p.accepts(&proof)) && c.approve(&request)
        })
    {
        return false;
    }
    j.sequence += 1;
    true
}
#[tauri::command]
pub fn apply_filter_change(
    state: State<Arc<Desktop>>,
    window: tauri::WebviewWindow,
    request: String,
    proof: String,
) -> bool {
    if window.label() != "main" || !window.is_visible().unwrap_or(false) {
        return false;
    }
    let mut j = state.job.lock().unwrap();
    if j.paused
        || j.quitting
        || !j.card.as_mut().is_some_and(|c| {
            c.preview.as_ref().is_some_and(|p| p.accepts(&proof)) && c.approve_change(&request)
        })
    {
        return false;
    }
    j.sequence += 1;
    true
}
#[tauri::command]
pub fn stop_proposal(state: State<Arc<Desktop>>, window: tauri::WebviewWindow, request: String) {
    if window.label() != "main" {
        return;
    }
    let mut j = state.job.lock().unwrap();
    if j.card.as_ref().is_some_and(|c| c.request == request) {
        j.stop_proposal()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn history_survives_snapshot_clones_and_deduplicates_phase_notifications() {
        let mut card = Card::new();
        card.request = "request".into();
        card.transition(Phase::Review);
        assert!(card.approve("request"));
        card.transition(Phase::Starting);
        card.transition(Phase::Running);
        let snapshot = card.clone();
        assert!(card.stop());
        assert!(!card.stop());
        card.transition(Phase::StoppedPending);
        assert_eq!(snapshot.activity.len(), 4);
        assert_eq!(card.activity.len(), 6);
        assert_eq!(card.activity.back().unwrap().phase, Phase::StoppedPending);
        for _ in 0..20 {
            card.transition(Phase::Reconciling);
            card.transition(Phase::StoppedPending);
        }
        assert_eq!(card.activity.len(), 32);
        assert_eq!(card.activity.front().unwrap().number, 15);
        assert_eq!(card.activity.back().unwrap().number, 46);
        assert_eq!(Card::new().activity.len(), 1);
    }
    #[test]
    fn exit_distinguishes_pending_receipt_from_unconfirmed_exit() {
        let mut job = Job::default();
        assert!(job.exit_notice().is_none());
        job.card = Some(Card::new());
        job.card.as_mut().unwrap().phase = Phase::Running;
        assert!(job.pending_work());
        job.stop_proposal();
        assert!(job.pending_work());
        job.card.as_mut().unwrap().phase = Phase::Unknown;
        assert!(!job.pending_work());
        assert!(job.exit_notice().unwrap().contains("无法确认"));
        job.card.as_mut().unwrap().phase = Phase::StoppedPending;
        assert!(job.exit_notice().unwrap().contains("待同步"));
        job.card.as_mut().unwrap().phase = Phase::Stopped;
        assert!(job.exit_notice().is_none());
    }
    #[test]
    fn write_requires_separate_matching_decision() {
        let mut c = Card::new();
        c.request = "id".into();
        c.phase = Phase::Review;
        assert!(!c.approve_change("id"));
        assert!(c.approve("id"));
        c.phase = Phase::ChangeReview;
        assert!(!c.approve_change("id"));
        c.codex = true;
        assert!(!c.approve("id"));
        assert!(!c.approve_change("stale"));
        assert!(c.approve_change("id"));
        assert!(!c.approve_change("id"));
    }
    #[test]
    fn text_cannot_leave_review_or_survive_missing_authorization() {
        let mut c = Card::new();
        c.transition(Phase::Review);
        c.text_task = true;
        c.prompt = Some("private fixture".into());
        assert!(c.for_view().prompt.is_none());
        assert!(c.stop());
        assert!(c.prompt.is_none());
    }

    #[test]
    fn snapshots_do_not_publish_a_result_before_successful_reconciliation() {
        let mut c = Card::new();
        c.execution = "exec".into();
        c.request = "request".into();
        c.native = true;
        c.approved = true;
        c.transition(Phase::Reconciling);
        assert!(c.attach_answer("exec", "request", true, "42".into()));
        for phase in [Phase::Reconciling, Phase::Unknown, Phase::StoppedPending] {
            c.transition(phase);
            let view = c.for_view();
            assert!(!view.linked);
            assert_eq!(view.answer, None);
        }
        c.transition(Phase::Proposed);
        assert_eq!(c.for_view().answer, Some("42".into()));
        assert!(c.for_view().linked);
        c.cancelled = true;
        assert!(c.for_view().answer.is_none());
    }
    #[test]
    fn native_answer_is_bound_to_one_approved_execution_and_request() {
        let mut c = Card::new();
        c.execution = "exec".into();
        c.request = "request".into();
        c.native = true;
        c.transition(Phase::Reconciling);
        assert!(!c.attach_answer("exec", "request", true, "42".into()));
        c.approved = true;
        assert!(!c.attach_answer("other", "request", true, "42".into()));
        assert!(!c.attach_answer("exec", "other", true, "42".into()));
        c.cancelled = true;
        assert!(!c.attach_answer("exec", "request", true, "42".into()));
        c.cancelled = false;
        assert!(c.attach_answer("exec", "request", false, "42".into()));
        assert!(!c.attach_answer("exec", "request", true, "1".into()));
        assert!(!c.linked);
        assert_eq!(c.answer, Some("42".into()));
    }
    #[test]
    fn one_decision_and_no_stale_approval() {
        let mut c = Card::new();
        assert!(!c.approve(""));
        c.phase = Phase::Review;
        c.request = "one".into();
        assert!(!c.approve("other"));
        assert!(c.approve("one"));
        assert!(!c.approve("one"));
        c.phase = Phase::Running;
        assert!(c.stop());
        assert_eq!(c.phase, Phase::Stopping);
        assert!(!c.stop());
        assert!(!c.approve("one"));
    }
}

use wumode_core::tools::proposal::completion;

#[tauri::command]
pub fn auto_finish(
    state: State<Arc<Desktop>>,
    window: tauri::WebviewWindow,
    cursor: [u8; 16],
    generation: i64,
    enabled: Option<bool>,
) -> Result<completion::Choice, String> {
    let d = state.inner();
    let visible = || {
        window.label() == "main" && window.is_visible().unwrap_or(false) && crate::product_enabled()
    };
    if !visible() {
        return Err("窗口不可用".into());
    }
    let Some(enable) = enabled else {
        return completion::read(&d.dir, cursor).map_err(|_| "无法读取本次委托".into());
    };
    let allowed = || {
        let j = d.job.lock().unwrap();
        visible() && !j.paused && !j.quitting
    };
    completion::select(&d.dir, cursor, generation, enable, |text| {
        allowed()
            && crate::cleanup::confirm_action(
                &window,
                text,
                "确认自动完成本次委托",
            )
            && allowed()
    })
    .map_err(|_| "委托已变化，请刷新后核对".into())
}
pub fn finish_timer(app: tauri::AppHandle) {
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(std::time::Duration::from_secs(60));
            let d = app.state::<Arc<Desktop>>();
            if d.job.lock().unwrap().quitting {
                break;
            }
            let live = || {
                let j = d.job.lock().unwrap();
                !j.paused && !j.quitting && !j.delegated()
            };
            if live() {
                let _ = completion::recover_pending(&d.dir, live);
            }
        }
    });
}
pub fn submit_evidence() -> i32 {
    use std::io::Write;
    use std::os::windows::fs::OpenOptionsExt;
    if !crate::product_enabled()
        || cfg!(feature = "smoke")
        || (!cfg!(debug_assertions)
            && wumode_core::distribution::inspect(PIN)
                != wumode_core::distribution::Status::Verified)
    {
        return 45;
    }
    let Some(local) = std::env::var_os("LOCALAPPDATA") else {
        return 45;
    };
    let dir = std::path::PathBuf::from(local).join(wumode_core::names::PREVIEW_ID);
    if wumode_core::names::migrate_app_data(&dir).is_err() {
        return 45;
    }
    let Ok(_lock) = std::fs::File::options()
        .read(true)
        .write(true)
        .share_mode(3)
        .open(dir.join("update.lock"))
    else {
        return 45;
    };
    if dir.join("update.pending").try_exists().unwrap_or(true) {
        return 45;
    }
    let mut bytes = Vec::new();
    if std::io::stdin()
        .take(65537)
        .read_to_end(&mut bytes)
        .is_err()
    {
        return 2;
    }
    let Ok(out) = completion::submit(&dir, &bytes) else {
        return 46;
    };
    let mut stdout = std::io::stdout().lock();
    let _ = writeln!(stdout, "{}", out.state);
    let _ = stdout.flush();
    if out.state == "done" { 0 } else { 47 }
}
