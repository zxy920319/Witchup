use super::*;
use std::collections::BTreeMap;
use wumode_core::{
    reports::{
        self, Period,
        plan::{self, Config, DAY, Id, Rule},
    },
    saved,
};
mod native;
pub(super) fn open(app: &AppHandle) {
    native::show_report(app)
}
fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

#[derive(Default, Clone, Serialize)]
pub(super) struct Plan {
    #[serde(flatten)]
    pub(super) config: Config,
    pub(super) notice: Option<String>,
    pub(super) message: Option<String>,
    #[serde(skip)]
    pub(super) growth: BTreeMap<Id, reports::Growth>,
    #[serde(skip)]
    pub(super) running: bool,
    next: i64,
    #[serde(skip)]
    due: Option<i64>,
    #[serde(skip)]
    retry: BTreeMap<Id, i64>,
    #[serde(skip)]
    early: Vec<Id>,
    #[serde(skip)]
    pending: u8,
    #[serde(skip)]
    last: Option<(i64, u8)>,
    #[serde(skip)]
    snooze: i64,
    #[serde(skip)]
    trend: BTreeMap<Id, String>,
    #[serde(skip)]
    check_at: i64,
    #[serde(skip)]
    activated: bool,
}
pub(super) struct Outcome(
    Rule,
    wumode_core::Result<(Option<reports::Growth>, Option<String>)>,
);
pub(super) fn evaluate(dir: &std::path::Path, rule: Rule, scan: i64) -> Outcome {
    let result = (|| {
        if rule.threshold == 0 {
            return Ok((None, None));
        }
        let growth = reports::growth_with_threshold(dir, scan, rule.threshold)?;
        Ok((growth, plan::trend(dir, rule.id, scan)?))
    })();
    Outcome(rule, result)
}
struct Decision {
    due: i64,
    start: bool,
    delayed: bool,
}
impl Plan {
    fn schedule(&self, t: i64, hour: u8, last: Option<i64>, idle: bool, urgent: bool) -> Decision {
        let baseline = last.unwrap_or(self.config.since.min(t));
        let due = if urgent {
            t
        } else if last.is_none() {
            baseline
        } else {
            baseline + DAY
        };
        let start = idle && t >= due && (urgent || hour >= self.config.hour);
        Decision {
            due,
            start,
            delayed: !start && t - baseline >= 2 * DAY,
        }
    }
}
impl Plan {
    pub(super) fn rule(&self, id: Option<Id>) -> Option<Rule> {
        self.config.roots.iter().find(|r| Some(r.id) == id).cloned()
    }
    pub(super) fn remove(&mut self, id: Id) {
        self.config.roots.retain(|r| r.id != id);
        if self.config.roots.is_empty() { self.config.recycle = false; }
        self.growth.remove(&id);
        self.trend.remove(&id);
        self.retry.remove(&id);
        self.early.retain(|root| *root != id);
        self.due = None;
        self.message = Some("已移除关联巡检目录。".into());
        if self.config.roots.is_empty() {
            *self = Self::default();
        }
    }
    pub(super) fn publish(&mut self, Outcome(rule, result): Outcome) {
        if self.rule(Some(rule.id)).as_ref() != Some(&rule) {
            return;
        }
        let Ok((alert, trend)) = result else {
            self.message = Some("无法核对目录增长，请查看扫描历史。".into());
            return;
        };
        self.retry.remove(&rule.id);
        self.early.retain(|id| *id != rule.id);
        self.due = None;
        self.check_at = 0;
        self.growth.remove(&rule.id);
        if let Some(g) = alert {
            self.pending = self.pending.max(g.level);
            self.growth.insert(rule.id, g);
        }
        self.trend.remove(&rule.id);
        if let Some(note) = trend {
            self.trend.insert(rule.id, note);
        }
        self.message = Some("已完成目录检查，结果见扫描历史。".into());
    }
    pub(super) fn summary(&self) -> Option<String> {
        let mut lines: Vec<_> = self.message.clone().into_iter().collect();
        if let Some(t) = self.due {
            let hours = (t - now() + 3599) / 3600;
            lines.push(if hours <= 0 {
                "目录已到期，等待空闲".into()
            } else {
                format!("下次目录检查约在 {hours} 小时后")
            });
        }
        (!lines.is_empty()).then(|| lines.join(" · "))
    }
    pub(super) fn trends(&self) -> Vec<String> {
        self.config
            .roots
            .iter()
            .enumerate()
            .filter_map(|(i, r)| {
                self.trend
                    .get(&r.id)
                    .map(|note| format!("巡检目录 {} · {}", i + 1, note))
            })
            .collect()
    }
    pub(super) fn snoozed(&self) -> bool {
        self.snooze > now()
    }
    fn has_alert(&self) -> bool {
        self.notice.is_some() || !self.growth.is_empty() || !self.trend.is_empty()
    }
    fn dismiss(&mut self) {
        self.notice = None;
        self.growth.clear();
        self.trend.clear();
        self.pending = 0;
        self.snooze = 0;
        self.early.clear();
    }
    #[cfg(feature = "smoke")]
    pub(super) fn fixture(&mut self, id: Id) {
        self.check_at = 0;
        if self.rule(Some(id)).is_none() {
            self.config.roots.push(Rule { id, threshold: 30 });
        }
        self.activated = true;
    }
}

fn worktree_due(next:&mut i64, now:i64, run:impl FnOnce()->bool){
    if now>=*next && run(){*next=now.saturating_add(3600)}
}
pub fn timer(app: AppHandle, d: Arc<Desktop>) {
    {
        let mut j = d.job.lock().unwrap();
        match plan::restore(&d.dir) {
            Ok(Some(cfg)) => {
                j.patrol.config = cfg;
                j.patrol.message = Some("已恢复持续授权，等待空闲。".into());
            }
            Ok(None) => {}
            Err(_) => j.patrol.message = Some("已暂停巡检，无法核对上次授权。请重新设置。".into()),
        }
        j.sequence += 1;
    }
    std::thread::spawn(move || {
        use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize};
        let initialized = unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.is_ok();
        let mut idle = native::Idle::default();
        let mut displayed = None;
        let mut next_worktree = 0i64;
        let mut tree_notice=None;
        let mut badge = false;
        loop {
            std::thread::sleep(std::time::Duration::from_secs(15));
            let (on, directories) = {
                let j = d.job.lock().unwrap();
                if j.quitting {
                    break;
                }
                (
                    !j.paused && j.patrol.config.enabled(),
                    !j.patrol.config.roots.is_empty(),
                )
            };
            if !on || !directories {
                idle = native::Idle::default();
            }
            if on {
                tick_ready(&d, directories && idle.ready());
                worktree_due(&mut next_worktree,now(),||crate::worktree_patrol::schedule(&d,&mut tree_notice));
                crate::worktree_patrol::NEXT.store(next_worktree,std::sync::atomic::Ordering::Relaxed);
            }
            let (active, level, summary) = {
                let mut j = d.job.lock().unwrap();
                let active = j.patrol.has_alert();
                let paused = j.paused;
                let level = if active && !paused && !native::quiet() {
                    j.patrol.take_notification(now())
                } else {
                    0
                };
                if level > 0 {
                    j.sequence += 1
                }
                let summary = if level >= 2 {
                    let p = &j.patrol;
                    if let Some(g) = p.growth.values().max_by_key(|g| g.bytes) {
                        format!(
                            "{} 个目录异常，最大增量 {:.1} GiB。点击查看变化。",
                            p.growth.len(),
                            g.bytes as f64 / 1073741824.
                        )
                    } else {
                        p.notice
                            .clone()
                            .unwrap_or_else(|| "点击查看巡检结果和空间变化".into())
                    }
                } else {
                    String::new()
                };
                (active && !j.patrol.snoozed(), level, summary)
            };
            if badge != active
                && let Some(tray) = app.tray_by_id("wumode")
            {
                let _ = tray.set_tooltip(Some(if active {
                    "WuMode · 有空间提醒"
                } else {
                    "WuMode"
                }));
                badge = active;
            }
            if !active {
                displayed = None;
            }
            if on && !native::quiet() && let Some(message)=tree_notice.take(){
                if let Ok(t)=native::toast(&app, 1, &message){displayed=Some(t)}
                let mut j=d.job.lock().unwrap();
                j.patrol.message=Some(message);
                j.sequence+=1;
            }
            if level >= 2 {
                match native::toast(&app, level, &summary) {
                    Ok(t) => displayed = Some(t),
                    Err(_) => {
                        let mut j = d.job.lock().unwrap();
                        j.patrol.message = Some("系统通知不可用，请在应用内查看空间提醒。".into());
                        j.sequence += 1;
                    }
                }
            }
        }
        drop(displayed);
        if initialized {
            unsafe { RoUninitialize() }
        }
    });
}
impl Plan {
    fn take_notification(&mut self, t: i64) -> u8 {
        if !self.has_alert() {
            self.pending = 0;
            self.snooze = 0;
            return 0;
        }
        let repeat = self.snooze != 0 && t >= self.snooze;
        if self.snooze > t && self.pending < 3 {
            return 0;
        }
        let level = if repeat {
            self.pending.max(2)
        } else {
            self.pending
        };
        if level < 2 || self.running {
            return 0;
        }
        self.pending = 0;
        self.snooze = 0;
        if !repeat
            && self
                .last
                .is_some_and(|(at, l)| t >= at && t - at < DAY && level <= l)
        {
            return 0;
        }
        self.last = Some((t, level));
        level
    }
}
#[cfg(feature = "smoke")]
pub(super) fn tick(d: &Arc<Desktop>) {
    tick_ready(d, true)
}
fn tick_ready(d: &Arc<Desktop>, idle: bool) {
    let Ok(_guard) = d.candidates.try_lock() else {
        return;
    };
    let t = now();
    let mut plan = {
        let j = d.job.lock().unwrap();
        if j.quitting || j.paused || !j.patrol.config.enabled() {
            return;
        }
        j.patrol.clone()
    };
    if plan.config.alerts && (t >= plan.next || plan.next > t + 3600) {
        let res = reports::capacity(
            &d.dir,
            t,
            plan.config.limit,
            plan.config.delta,
            &plan.config.volumes,
        );
        let mut targets = Vec::new();
        if let Ok((reports::Capacity::Notice(_, _, drives), _)) = &res
            && let Ok(choices) = saved::list(&d.dir)
        {
            targets = choices
                .into_iter()
                .filter(|c| {
                    plan.rule(Some(c.id)).is_some()
                        && c.label
                            .as_ref()
                            .and_then(|s| s.chars().next())
                            .is_some_and(|l| drives.contains(&l.to_ascii_uppercase()))
                })
                .map(|c| c.id)
                .collect();
        }
        let mut j = d.job.lock().unwrap();
        let p = &mut j.patrol;
        p.next = res.as_ref().map(|(_, n)| *n as i64).unwrap_or(t + 3600);
        match res {
            Ok((reports::Capacity::Notice(s, level, _), _)) => {
                p.notice = Some(s);
                p.pending = p.pending.max(level);
                if level >= 2 {
                    p.early = targets;
                    p.check_at = 0;
                }
            }
            Ok((reports::Capacity::Clear, _)) => p.notice = None,
            Err(_) => p.notice = Some("无法读取本地磁盘容量".into()),
            _ => {}
        }
        plan = p.clone();
        j.sequence += 1;
    }
    if !plan.activated
        && plan.early.is_empty()
        && plan
            .due
            .is_some_and(|target| target > t && target <= t + DAY)
        && plan.retry.is_empty()
    {
        return;
    }
    if plan.config.roots.is_empty() || (plan.check_at > t && plan.check_at <= t + 300) {
        return;
    }
    {
        let mut j = d.job.lock().unwrap();
        if j.grant.is_some() || j.backup_review_stop.is_some() || j.quitting || j.paused {
            return;
        }
        j.patrol.check_at = t + 60;
    }
    let Ok(choices) = saved::list(&d.dir) else {
        let mut j = d.job.lock().unwrap();
        j.patrol.message = Some("暂时无法读取常用目录，稍后重试。".into());
        j.sequence += 1;
        return;
    };
    let mut delayed = false;
    let local_hour = unsafe {
        let mut clock = windows_sys::Win32::Foundation::SYSTEMTIME::default();
        windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut clock);
        clock.wHour as u8
    };
    let mut due = None::<i64>;
    for rule in &plan.config.roots {
        let id = rule.id;
        let Some(_label) = choices
            .iter()
            .find(|c| c.id == id)
            .and_then(|c| c.label.as_ref())
        else {
            continue;
        };
        let urgent = plan.early.contains(&id);
        if !plan.activated
            && !urgent
            && plan
                .retry
                .get(&id)
                .is_some_and(|n| *n > t && *n <= t + 3600)
        {
            continue;
        }
        let Ok(last) = plan::last_success(&d.dir, id, t) else {
            continue;
        };
        let decision = plan.schedule(t, local_hour, last, idle, urgent);
        due = Some(due.map_or(decision.due, |other| other.min(decision.due)));
        if !decision.start && !plan.activated {
            delayed |= decision.delayed;
            continue;
        }
        let start = || -> wumode_core::Result<()> {
            let image = worker_image()?;
            let grant = saved::authorize(&d.dir, id, false, |_| true)?.background();
            run_selected(
                d.clone(),
                image,
                grant,
                false,
                Some(id),
                Vec::new(),
                true,
                |_| {},
            )?;
            Ok(())
        };
        let success = start().is_ok();
        let mut j = d.job.lock().unwrap();
        j.patrol.activated = false;
        j.patrol.check_at = 0;
        j.patrol.early.retain(|x| *x != id);
        j.patrol.due = None;
        if success && !j.patrol.running {
            return;
        }
        j.patrol.retry.insert(id, t + 3600);
        j.patrol.message = Some(
            if success {
                "正在巡检，结果见扫描历史。"
            } else {
                "目录不可用或组件忙，一小时后重试。请核对常用目录。"
            }
            .into(),
        );
        j.sequence += 1;
        return;
    }
    let mut j = d.job.lock().unwrap();
    if j.patrol.due != due {
        j.patrol.due = due;
        j.sequence += 1;
    }
    if delayed
        && !j
            .patrol
            .message
            .as_deref()
            .is_some_and(|s| s.contains("48 小时"))
    {
        j.patrol.message = Some("巡检已延迟超过 48 小时，等待空闲或手动扫描。".into());
        j.sequence += 1;
    }

    j.patrol.activated = false;
}

fn matched(d: &Desktop, scan: i64) -> Result<Id, String> {
    d.job
        .lock()
        .unwrap()
        .patrol
        .growth
        .iter()
        .find(|(_, g)| g.scan == scan)
        .map(|(id, _)| *id)
        .ok_or("提醒已失效".into())
}
#[tauri::command]
pub async fn patrol_files(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    scan: i64,
) -> Result<Vec<(String, i64)>, String> {
    let d = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        if !product_enabled() || window.label() != "main" || !window.is_visible().unwrap_or(false) {
            return Err("窗口不可用".into());
        }
        matched(&d, scan)?;
        let rows = wumode_core::growing_files(&d.dir, scan).map_err(|_| "扫描明细已过期")?;
        matched(&d, scan)?;
        Ok(rows)
    })
    .await
    .map_err(|_| "读取中断")?
}
#[derive(serde::Deserialize)]
#[serde(rename_all = "lowercase", tag = "kind", deny_unknown_fields)]
pub enum Action {
    Read,
    Stop,
    Ignore,
    Later,
    Folder { scan: i64 },
    Summary,
    Enable,
    Export { scan: i64 },
}
#[derive(Serialize)]
pub struct View {
    plan: Plan,
    choices: Vec<saved::Choice>,
    rows: Vec<reports::Row>,
    result: Option<&'static str>,
}
#[tauri::command]
pub async fn patrol(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    action: Action,
    period: Period,
) -> Result<View, String> {
    let d = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || run(&d, &window, action, period))
        .await
        .map_err(|_| "巡检中断")?
}
// Build the plan from today's saved locations, never from paths supplied by the UI.
fn automatic_plan(choices: &[saved::Choice], since: i64) -> Result<Config, String> {
    let mut folders = Vec::<(std::path::PathBuf, Id)>::new();
    for choice in choices {
        let Some(label) = &choice.label else { continue };
        let path = std::path::PathBuf::from(label.to_lowercase());
        if folders.iter().any(|(parent, _)| path.starts_with(parent)) {
            continue;
        }
        folders.retain(|(child, _)| !child.starts_with(&path));
        folders.push((path, choice.id));
    }
    if folders.is_empty() {
        return Err("请先在「文件盘点」保存常用目录".into());
    }
    if folders.len() > saved::MAX_CHOICES {
        return Err("最多巡检 512 个独立目录，请在「文件盘点」合并或减少常用目录。".into());
    }
    let config = Config {
        roots: folders
            .into_iter()
            .map(|(_, id)| Rule { id, threshold: 30 })
            .collect(),
        alerts: true,
        persistent: true,
        limit: 20,
        delta: 50,
        since,
        ..Default::default()
    };
    config.validate().map_err(|_| "无法创建巡检计划")?;
    Ok(config)
}

fn run(
    d: &Desktop,
    w: &tauri::WebviewWindow,
    action: Action,
    period: Period,
) -> Result<View, String> {
    let visible =
        || crate::product_enabled() && w.label() == "main" && w.is_visible().unwrap_or(false);
    if !visible() {
        return Err("窗口不可用".into());
    }
    let _guard = d.candidates.try_lock().map_err(|_| "请稍后重试")?;
    let summary = matches!(action, Action::Summary);
    let mut result = Some("已取消");
    match action {
        Action::Read | Action::Summary => result = None,
        Action::Stop => {
            let mut j = d.job.lock().unwrap();
            if j.patrol.running
                && let Some(g) = &j.grant
            {
                g.revoke();
            }
            // Do not show "off" until a persistent authorization really has been revoked.
            if plan::persist(&d.dir, None).is_err() {
                j.patrol.message = Some("持续授权未能清除，请重试关闭。".into());
                j.sequence += 1;
                return Err("保存失败，巡检仍处于授权状态，请重试关闭。".into());
            }
            j.patrol = Plan::default();
            j.sequence += 1;
            result = Some("已停止巡检和提醒，保留扫描历史");
        }
        Action::Ignore | Action::Later => {
            let mut j = d.job.lock().unwrap();
            if !j.patrol.has_alert() {
                return Err("提醒已失效".into());
            }
            if matches!(action, Action::Later) {
                j.patrol.pending = 0;
                j.patrol.snooze = now() + 3600;
                result = Some("一小时后再次提醒");
            } else {
                let ids: Vec<_> = j.patrol.config.roots.iter().map(|r| r.id).collect();
                plan::acknowledge(&d.dir, &ids).map_err(|_| "无法更新比较基线")?;
                j.patrol.dismiss();
                result = Some("已忽略本次异常，以最新完整扫描为基线");
            }
            j.sequence += 1;
        }
        Action::Folder { scan } => {
            let id = matched(d, scan)?;
            let mut path = String::new();
            let _grant = saved::authorize(&d.dir, id, false, |s| {
                path = s.into();
                true
            })
            .map_err(|_| "目录已变化，请重新选择")?;
            if !visible() {
                return Err("窗口已隐藏".into());
            }
            vault::open_directory(std::path::Path::new(&path)).map_err(|_| "无法打开该目录")?;
            result = Some("已打开目录");
        }
        Action::Enable => {
            if std::env::args_os().len() != 1 && !std::env::args_os().skip(1).eq(["--settings"]) {
                return Err("请从普通桌面入口设置有效巡检".into());
            }
            if d.job.lock().unwrap().patrol.config.enabled() {
                return Err("请先停止原计划".into());
            }
            let choices = saved::list(&d.dir).map_err(|_| "无法读取目录")?;
            let config = automatic_plan(&choices, now())?;
            let mut note = String::from(
                "每天空闲时检查以下常用目录，每小时检查本机磁盘空间。\n只查看文件信息，发现异常会提醒你，不会删除文件。\n\n",
            );
            for rule in &config.roots {
                let label = choices
                    .iter()
                    .find(|c| c.id == rule.id)
                    .and_then(|c| c.label.as_ref())
                    .ok_or("目录失效")?;
                note.push_str(label);
                note.push('\n');
            }
            note.push_str("\n下次打开 WuMode 会继续巡检，随时可以关闭。");
            let mut page = String::new();
            for line in note.lines() {
                if page.encode_utf16().count() + line.encode_utf16().count() > 1750 {
                    if !visible()
                        || !cleanup::confirm_action(
                            w,
                            &page,
                            windows_sys::w!("核对巡检范围 · 继续确认"),
                        )
                    {
                        return Err("已取消，自动巡检仍处于关闭状态".into());
                    }
                    page.clear();
                }
                page.push_str(line);
                page.push('\n');
            }
            if visible()
                && cleanup::confirm_action(w, &page, windows_sys::w!("开启自动巡检？"))
                && visible()
            {
                for r in &config.roots {
                    saved::authorize(&d.dir, r.id, false, |_| true)
                        .map_err(|_| "目录身份已变化，未启用巡检")?;
                }
                if !visible() {
                    return Err("窗口已隐藏".into());
                }
                plan::persist(&d.dir, Some(&config)).map_err(|_| "无法保存授权，巡检未启用")?;
                let mut j = d.job.lock().unwrap();
                j.patrol = Plan {
                    config,
                    ..Default::default()
                };
                j.sequence += 1;
                result = Some("已开启自动巡检");
            } else {
                result = Some("已取消，自动巡检仍处于关闭状态");
            }
        }
        Action::Export { scan } => {
            if let Some(folder) = rfd::FileDialog::new()
                .set_title("保存汇总报告并定位")
                .pick_folder()
                && visible()
            {
                let shown = reports::export(&d.dir, &folder, period, scan, |file| {
                    if !visible() {
                        return Err("window no longer available".into());
                    }
                    vault::reveal(&file.canonicalize()?)
                })
                .map_err(|_| "导出失败，请刷新或重新选择本地目录")?;
                result = Some(if shown {
                    "已导出并定位"
                } else {
                    "已导出，无法打开所在目录"
                })
            }
        }
    }
    if !visible() {
        return Err("窗口不可用".into());
    }
    Ok(View {
        plan: d.job.lock().unwrap().patrol.clone(),
        choices: saved::list(&d.dir).map_err(|_| "读取目录失败")?,
        rows: if summary {
            Vec::new()
        } else {
            reports::rows(&d.dir, period).map_err(|_| "读取报告失败")?
        },
        result,
    })
}
#[cfg(all(test, feature = "smoke"))]
#[test]
#[ignore = "interactive Explorer selection of one generated report"]
fn interactive_report_selection() -> wumode_core::Result<()> {
    if wumode_core::names::env_var("WUMODE_SHELL_FIXTURE", "WITCHUP_SHELL_FIXTURE").as_deref() != Ok("temporary-report-and-settings") {
        return Err("explicit selection required".into());
    }
    let temp = tempfile::Builder::new()
        .prefix("witchup-report-")
        .tempdir()?;
    let file = temp.path().join("本地 月报.md");
    std::fs::write(&file, b"# fixture")?;
    let path = file.canonicalize()?;
    vault::reveal(&path)?;
    std::thread::sleep(std::time::Duration::from_secs(3));
    assert_eq!(std::fs::read(path)?, b"# fixture");
    Ok(())
}
#[cfg(test)]
mod patrol_tests {
    #[test]
    fn worktree_startup_hourly_pause_retry_and_restart(){
        let mut next=0;
        worktree_due(&mut next,100,||true);
        assert_eq!(next,3700);
        worktree_due(&mut next,3699,||panic!("duplicate"));
        worktree_due(&mut next,3700,||false);
        assert_eq!(next,3700);
        worktree_due(&mut next,3715,||true);
        assert_eq!(next,7315);
        next=0;
        worktree_due(&mut next,3720,||true);
        assert_eq!(next,7320);
    }
    use super::*;
    #[test]
    fn automatic_plan_requires_folders_and_avoids_duplicate_scans() {
        let choice = |n, path: &str| saved::Choice {
            category: None,
            id: [n; 16],
            label: Some(path.into()),
        };
        let unavailable = saved::Choice {
            category: None,
            id: [0; 16],
            label: None,
        };
        assert!(automatic_plan(&[], 1).is_err());
        assert!(automatic_plan(&[unavailable], 1).is_err());
        let plan = automatic_plan(
            &[
                choice(1, r"D:\Work\cache"),
                choice(2, r"D:\work"),
                choice(3, r"D:\WORK"),
                choice(4, r"D:\workshop"),
                choice(5, r"D:\work\temp"),
            ],
            1,
        )
        .unwrap();
        assert_eq!(
            plan.roots.iter().map(|r| r.id).collect::<Vec<_>>(),
            vec![[2; 16], [4; 16]]
        );
        assert!(plan.persistent && plan.alerts);
        assert!(plan.roots.iter().all(|r| r.threshold == 30));
        assert_eq!((plan.limit, plan.delta, plan.hour), (20, 50, 0));
        let many: Vec<_> = (0..33)
            .map(|n| choice(n, &format!(r"D:\folder{n}")))
            .collect();
        assert_eq!(automatic_plan(&many, 1).unwrap().roots.len(), 33);
    }
    #[test]
    fn idle_missed_manual_retry_and_early_scan() {
        let mut p = Plan::default();
        p.config.hour = 8;
        assert!(p.schedule(0, 8, None, true, false).start);
        assert!(!p.schedule(DAY - 1, 12, Some(0), true, false).start);
        assert!(p.schedule(DAY, 8, Some(0), true, false).start);
        assert!(!p.schedule(DAY, 7, Some(0), true, false).start);
        assert!(!p.schedule(DAY, 10, Some(DAY - 5), true, false).start);
        assert!(p.schedule(2 * DAY, 10, Some(0), false, false).delayed);
        assert!(p.schedule(3 * DAY, 10, Some(0), true, false).start);
        assert!(p.schedule(3600, 2, Some(0), true, true).start);
        assert!(!p.schedule(3600, 2, Some(0), false, true).start);
    }
    #[test]
    fn one_notification_until_escalation_or_snooze_expiry() {
        let mut p = Plan {
            notice: Some("capacity".into()),
            pending: 2,
            ..Default::default()
        };
        assert_eq!(p.take_notification(100), 2);
        p.pending = 2;
        assert_eq!(p.take_notification(200), 0);
        p.pending = 3;
        assert_eq!(p.take_notification(201), 3);
        p.snooze = 4000;
        assert_eq!(p.take_notification(3999), 0);
        assert_eq!(p.take_notification(4000), 2);
        p.dismiss();
        assert_eq!(p.take_notification(5000), 0);
    }
    #[test]
    fn removed_scope_cannot_publish_and_multiple_roots_coexist() {
        let a = Rule {
            id: [1; 16],
            threshold: 30,
        };
        let b = Rule {
            id: [2; 16],
            threshold: 30,
        };
        let mut p = Plan::default();
        p.config.alerts = true;
        p.config.roots = vec![a.clone(), b.clone()];
        let change = |rule: Rule| {
            Outcome(
                rule,
                Ok((
                    Some(reports::Growth {
                        scan: 2,
                        previous: 1,
                        elapsed: DAY,
                        bytes: 31 << 30,
                        level: 2,
                    }),
                    None,
                )),
            )
        };
        p.publish(change(a.clone()));
        p.publish(change(b.clone()));
        assert_eq!(p.growth.len(), 2);
        p.remove(a.id);
        p.publish(change(a));
        assert_eq!(p.growth.len(), 1);
        assert!(p.config.alerts);
        p.remove(b.id);
        assert!(!p.config.enabled());
    }
}
