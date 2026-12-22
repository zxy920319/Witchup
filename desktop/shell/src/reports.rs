use super::*;
use witchup_core::{
    reports::{self, Period},
    saved,
};
#[derive(Default, Clone, Serialize)]
pub(super) struct Plan {
    pub root: Option<[u8; 16]>,
    hour: u8,
    pub(super) alerts: bool,
    pub(super) growth: Option<reports::Growth>,
    limit: u32,
    delta: u32,
    pub(super) notice: Option<String>,
    pub(super) message: Option<&'static str>,
    #[serde(skip)]
    next: u64,
    #[serde(skip)]
    pub(super) running: bool,
}
pub fn timer(d: Arc<Desktop>) {
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(std::time::Duration::from_secs(15));
            if d.job.lock().unwrap().quitting {
                break;
            }
            tick(&d)
        }
    });
}
pub(super) fn tick(d: &Arc<Desktop>) {
    let Ok(_guard) = d.candidates.try_lock() else {
        return;
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let plan = {
        let j = d.job.lock().unwrap();
        if j.quitting || j.paused || j.grant.is_some() || j.backup_review_stop.is_some() {
            return;
        }
        j.patrol.clone()
    };
    if plan.alerts && now >= plan.next {
        let alert = reports::capacity(&d.dir, now as i64, plan.limit, plan.delta);
        let mut j = d.job.lock().unwrap();
        j.patrol.next = alert
            .as_ref()
            .map(|(_, next)| *next)
            .unwrap_or(now + reports::CAPACITY_INTERVAL);
        j.sequence += 1;
        match alert {
            Ok((reports::Capacity::Notice(s), _)) => j.patrol.notice = Some(s),
            Ok((reports::Capacity::Clear, _)) => j.patrol.notice = None,
            Err(_) => j.patrol.notice = Some("无法读取本地磁盘容量".into()),
            _ => {}
        }
    }
    let Some(id) = plan.root else { return };
    let result = reports::due(&d.dir, id, plan.hour, now as i64, || {
        let image = worker_image()?;
        let grant = saved::authorize(&d.dir, id, false, |_| true)?;
        begin_scan(d.clone(), image, grant, false, Some(id))?;
        Ok(())
    });
    let mut j = d.job.lock().unwrap();
    match result {
        Ok(true) => {
            j.patrol.message = Some("今日巡检已启动，结果见扫描历史");
            j.patrol.running = j.saved_root == Some(id)
        }
        Ok(false) => {}
        Err(_) => {
            j.sequence += 1;
            j.patrol.root = None;
            j.patrol.message = Some("无法启动，定时授权已停止。请重新核对目录和组件。")
        }
    }
}
#[derive(serde::Deserialize)]
#[serde(rename_all = "lowercase", tag = "kind", deny_unknown_fields)]
pub enum Action {
    Read,
    Stop,
    Enable {
        root: Option<[u8; 16]>,
        hour: u8,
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
                j.sequence += 1
            }
            j.patrol = Plan::default();
            j.sequence += 1;
            result = Some("已停止巡检和提醒")
        }
        Action::Enable {
            root,
            hour,
            alerts,
            limit,
            delta,
        } => {
            if limit == 0
                || delta == 0
                || hour > 23
                || (!alerts && root.is_none())
                || std::env::args_os().len() != 1
            {
                return Err("请从普通桌面入口设置有效巡检".into());
            }
            let mut j = d.job.lock().unwrap();
            if j.patrol.root.is_some() || j.patrol.alerts {
                return Err("请先停止原计划".into());
            }
            drop(j);
            let mut note = String::from("授权仅持续到本次退出，托盘运行期间仍生效。\n");
            if let Some(id) = root {
                let path = saved::list(&d.dir)
                    .map_err(|_| "无法读取目录")?
                    .into_iter()
                    .find(|c| c.id == id)
                    .and_then(|c| c.label)
                    .ok_or("目录失效")?;
                note.push_str(&format!(
                    "每日 {hour} 点后首次空闲时，仅扫描以下目录的元数据，不查重。与同范围完整记录对比并在应用内提示异常增长。\n{path}\n"
                ));
            }
            if alerts {
                if limit == 20 {
                    note.push_str("剩余不足 50 GiB 时先提示关注。");
                }
                note.push_str(&format!("每小时检查所有本地固定磁盘的可用空间，保留一天样本。低于 {limit} GiB、约一小时减少至少 30 GiB 或一天内减少至少 {delta} GiB 时在应用内提醒。"))
            }
            if cleanup::confirm_action(w, &note, windows_sys::w!("确认本次巡检授权")) && visible()
            {
                j = d.job.lock().unwrap();
                j.patrol = Plan {
                    root,
                    hour,
                    alerts,
                    limit,
                    delta,
                    ..Plan::default()
                };
                j.sequence += 1;
                result = Some("本次运行已授权")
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
