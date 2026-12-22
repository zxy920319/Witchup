use super::*;
use std::collections::BTreeMap;
use witchup_core::{
    reports::{
        self, Period,
        plan::{self, Config, DAY, Id, Rule, Volume},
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
    witchup_core::Result<(Option<reports::Growth>, Option<String>)>,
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
impl Plan {
    pub(super) fn rule(&self, id: Option<Id>) -> Option<Rule> {
        self.config.roots.iter().find(|r| Some(r.id) == id).cloned()
    }
    pub(super) fn remove(&mut self, id: Id) {
        self.config.roots.retain(|r| r.id != id);
        self.growth.remove(&id);
        self.trend.remove(&id);
        self.retry.remove(&id);
        self.message = Some("已移除关联巡检目录。".into());
        if !self.config.enabled() {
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
                tick_ready(&d, directories && idle.ready())
            }
            let (active, level) = {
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
                (active && !j.patrol.snoozed(), level)
            };
            if badge != active
                && let Some(tray) = app.tray_by_id("witchup")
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
            if level >= 2 {
                match native::toast(&app, level) {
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
        return;
    };
    let mut delayed = false;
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
        let age = t - last.unwrap_or(plan.config.since);
        let target = if urgent {
            t
        } else {
            last.map_or(plan.config.since, |s| s + DAY)
        };
        due = Some(due.map_or(target, |other| other.min(target)));
        if !plan.activated && !urgent && last.is_some() && age < DAY {
            continue;
        }
        if !idle && !plan.activated {
            delayed |= age >= 2 * DAY;
            continue;
        }
        let start = || -> witchup_core::Result<()> {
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
    if delayed {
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
        let rows = witchup_core::growing_files(&d.dir, scan).map_err(|_| "扫描明细已过期")?;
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
    Folder {
        scan: i64,
    },
    Enable {
        root: Option<[u8; 16]>,
        hour: u8,
        #[serde(default)]
        roots: Vec<Rule>,
        #[serde(default)]
        volumes: Vec<Volume>,
        #[serde(default)]
        persistent: bool,
        alerts: bool,
        limit: u32,
        delta: u32,
    },
    Export {
        scan: i64,
    },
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
    let mut result = Some("已取消");
    match action {
        Action::Read => result = None,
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
        Action::Enable {
            root,
            hour,
            alerts,
            limit,
            delta,
            mut roots,
            volumes,
            persistent,
        } => {
            if let Some(id) = root {
                roots.push(Rule { id, threshold: 30 });
            }
            let config = Config {
                roots,
                volumes,
                alerts,
                limit,
                delta,
                persistent,
                since: now(),
            };
            config.validate().map_err(|_| "巡检范围或阈值无效")?;
            if hour > 23 || std::env::args_os().len() != 1 {
                return Err("请从普通桌面入口设置有效巡检".into());
            }
            if d.job.lock().unwrap().patrol.config.enabled() {
                return Err("请先停止原计划".into());
            }
            let mut note = String::from(if persistent {
                "持续授权：以后正常启动 WuMode 时自动恢复，关闭开关即可撤销。\n"
            } else {
                "仅本次运行有效，退出即停止。\n"
            });
            let choices = saved::list(&d.dir).map_err(|_| "无法读取目录")?;
            let mut paths = Vec::<String>::new();
            if !config.roots.is_empty() {
                note.push_str(
                    "每日空闲时仅扫描下列目录元数据，不查重、不删除。磁盘异常时可提前检查。\n",
                );
            }
            for rule in &config.roots {
                let label = choices
                    .iter()
                    .find(|c| c.id == rule.id)
                    .and_then(|c| c.label.as_ref())
                    .ok_or("目录失效")?;
                let lower = label.to_lowercase();
                let path = std::path::Path::new(&lower);
                if paths
                    .iter()
                    .any(|old| path.starts_with(old) || std::path::Path::new(old).starts_with(path))
                {
                    return Err("已选目录存在包含关系，请仅保留父目录或子目录，避免重复统计".into());
                }
                paths.push(lower);
                note.push_str(&format!(
                    "{label} · {}\n",
                    if rule.threshold == 0 {
                        "仅记录".into()
                    } else {
                        format!("增长 {} GiB 提醒", rule.threshold)
                    }
                ));
            }
            if alerts {
                note.push_str(&format!("每小时检查所有本地固定磁盘，保留一天容量样本。默认剩余不足 {limit} GiB、约一小时减少 30 GiB 或一天减少 {delta} GiB 提醒。\n"));
                for v in &config.volumes {
                    note.push_str(&format!(
                        "{} 盘：剩余不足 {}，一小时减少 {}，一天减少 {} GiB。\n",
                        v.letter, v.limit, v.rapid, v.delta
                    ));
                }
            }
            note.push_str("异常时显示应用内或 Windows 通知。");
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
                        return Err("已取消，未保存巡检授权".into());
                    }
                    page.clear();
                }
                page.push_str(line);
                page.push('\n');
            }
            if visible()
                && cleanup::confirm_action(w, &page, windows_sys::w!("确认自动巡检授权"))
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
                    message: Some("已启用，将在空闲 5 分钟后检查到期目录。".into()),
                    ..Default::default()
                };
                j.sequence += 1;
                result = Some(if persistent {
                    "已启用持续巡检"
                } else {
                    "本次运行已授权"
                });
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
        rows: reports::rows(&d.dir, period).map_err(|_| "读取报告失败")?,
        result,
    })
}
#[cfg(all(test, feature = "smoke"))]
#[test]
#[ignore = "interactive Explorer selection of one generated report"]
fn interactive_report_selection() -> witchup_core::Result<()> {
    if std::env::var("WITCHUP_SHELL_FIXTURE").as_deref() != Ok("temporary-report-and-settings") {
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
    use super::*;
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
        p.publish(change(b));
        assert_eq!(p.growth.len(), 2);
        p.remove(a.id);
        p.publish(change(a));
        assert_eq!(p.growth.len(), 1);
    }
}
