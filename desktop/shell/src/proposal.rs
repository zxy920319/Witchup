use super::*;
pub mod batch;
use std::io::Read;
use witchup_core::delegation::Capability;
use witchup_core::tools::proposal::{Controls, Phase};

#[derive(Clone, Serialize)]
pub struct Card {
    pub phase: Phase,
    project: String,
    ticket: String,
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
    fn new() -> Self {
        Self {
            phase: Phase::Checking,
            project: String::new(),
            ticket: String::new(),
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
    fn approve(&mut self, request: &str) -> bool {
        if self.phase != Phase::Review
            || self.cancelled
            || self.approved
            || self.request != request
            || request.is_empty()
        {
            return false;
        }
        self.prompt = None;
        self.approved = true;
        self.phase = Phase::Starting;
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
        self.phase = Phase::Applying;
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
        self.phase = Phase::Stopping;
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
                if phase != Phase::Review {
                    c.prompt = None;
                }
                c.phase = phase
            }
            job.sequence += 1
        }
    }
    fn review(
        &self,
        project: String,
        ticket: String,
        request: String,
        revision: i64,
        capability: Capability,
        prompt: Option<&str>,
    ) {
        let mut j = self.job.lock().unwrap();
        if !j.quitting
            && let Some(c) = j.card.as_mut()
            && !c.cancelled
        {
            c.phase = Phase::Review;
            c.project = project;
            c.text_task = prompt.is_some();
            c.prompt = prompt.map(str::to_owned);
            c.ticket = ticket;
            c.request = request;
            c.revision = revision;
            c.codex = matches!(
                capability,
                Capability::CodexFilterChange
                    | Capability::CodexNativeCheck
                    | Capability::CodexText
            );
            c.dsh_api = matches!(capability, Capability::DshApiCheck | Capability::DshApiText);
            c.agy = matches!(capability, Capability::AgyNativeCheck | Capability::AgyText);
            c.native = prompt.is_some()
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
    fn answer(&self, request: &str, linked: bool, value: String) {
        let mut j = self.job.lock().unwrap();
        if !j.quitting
            && let Some(c) = j.card.as_mut()
            && c.request == request
            && c.phase == Phase::Reconciling
            && c.native
            && c.approved
            && !c.cancelled
        {
            c.linked = linked;
            c.answer = Some(value);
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
            .and_then(|_| witchup_core::tools::proposal::Schedule::parse(&bytes).ok());
        let mut job = d.job.lock().unwrap();
        job.binding_event = None;
        job.schedule_error = schedule.is_none();
        job.schedule = schedule;
        job.sequence += 1;
    });
}
fn can_schedule(job: &Job, request: &str) -> bool {
    !job.paused
        && !job.quitting
        && !job.pairing
        && job.card.is_none()
        && job.copy_stop.is_none()
        && job.schedule.as_ref().is_some_and(|s| s.request == request)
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
        job.pairing = true;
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
            job.pairing && !job.quitting && !job.paused && job.schedule.as_ref().is_some_and(|s|s.request==schedule.request)
        };
        if rfd::MessageDialog::new()
            .set_title(if revoke {"断开本次配对？"} else {"只读核对 Hub 绑定？"})
            .set_description(message)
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
    job.pairing = false;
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
        job.pairing = true;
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
            job.pairing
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
                    rfd::MessageDialog::new()
                        .set_title("核对本机配对")
                        .set_description(message)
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
        rfd::MessageDialog::new()
            .set_title("等待所有者确认")
            .set_description(format!(
                "请在 Hub 独立核对本次配对指纹，确认后再请求调度。\n{fingerprint}"
            ))
            .show();
        Ok(live())
    })
    .await
    .unwrap_or_else(|_| Err("配对中断".into()));
    let mut job = state.job.lock().unwrap();
    job.pairing = false;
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
    std::thread::spawn(move || {
        let phase =
            witchup_core::tools::proposal::run(&d.dir, &plan, &*d, None).unwrap_or(Phase::Unknown);
        if phase == Phase::StoppedPending
            && let Some(card) = d.job.lock().unwrap().card.as_mut()
        {
            card.plan = Some(plan)
        }
        d.display(phase);
    });
    true
}
pub fn start(d: Arc<Desktop>, input: Option<witchup_core::tools::proposal::LocalInput>) {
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
                let phase = witchup_core::tools::proposal::run(&d.dir, &bytes, &*d, input).ok()?;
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
) -> Result<Vec<witchup_core::tools::proposal::TaskRow>, String> {
    if window.label() != "main"
        || !window.is_visible().unwrap_or(false)
        || state.job.lock().unwrap().quitting
    {
        return Err("unavailable".into());
    }
    witchup_core::tools::proposal::recent(&state.dir).map_err(|_| "unavailable".to_owned())
}
#[tauri::command]
pub fn selected_answer(
    cursor: [u8; 16],
    state: State<Arc<Desktop>>,
    window: tauri::WebviewWindow,
) -> Result<witchup_core::tools::proposal::Saved, String> {
    if window.label() != "main"
        || !window.is_visible().unwrap_or(false)
        || state.job.lock().unwrap().quitting
    {
        return Err("unavailable".into());
    }
    witchup_core::tools::proposal::selected(&state.dir, cursor)
        .map_err(|_| "unavailable".to_owned())
}
#[tauri::command]
pub fn latest_answer(
    before: Option<[u8; 16]>,
    state: State<Arc<Desktop>>,
    window: tauri::WebviewWindow,
) -> Result<Option<witchup_core::tools::proposal::Saved>, String> {
    if window.label() != "main"
        || !window.is_visible().unwrap_or(false)
        || state.job.lock().unwrap().quitting
    {
        return Err("unavailable".into());
    }
    witchup_core::tools::proposal::latest(&state.dir, before).map_err(|_| "unavailable".to_owned())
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
        card.phase = Phase::Reconciling;
        job.sequence += 1;
        plan
    };
    std::thread::spawn(move || {
        let phase = witchup_core::tools::proposal::sync_stop(&d.dir, &plan)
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
) -> bool {
    if window.label() != "main" || !window.is_visible().unwrap_or(false) {
        return false;
    }
    let mut j = state.job.lock().unwrap();
    if j.paused || j.quitting || !j.card.as_mut().is_some_and(|c| c.approve(&request)) {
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
) -> bool {
    if window.label() != "main" || !window.is_visible().unwrap_or(false) {
        return false;
    }
    let mut j = state.job.lock().unwrap();
    if j.paused || j.quitting || !j.card.as_mut().is_some_and(|c| c.approve_change(&request)) {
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
