use super::*;
use witchup_core::review::CheckoutRemoval;

// Only fixed, localized outcomes are held here. No paths or remote diagnostics.
static SKIPPED: std::sync::LazyLock<Mutex<std::collections::BTreeMap<String, String>>> =
    std::sync::LazyLock::new(Default::default);

#[derive(Serialize)]
pub struct RemovalView {
    key: String,
    ticket: String,
    description: String,
    automatic: bool,
    phase: String,
    reason: Option<String>,
}

#[tauri::command]
pub async fn checkout_removal(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    cursor: [u8; 16],
    action: String,
    key: String,
) -> Result<Option<RemovalView>, String> {
    let d = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let live = || check(&window, &d);
        if !live() {
            return Err("桌面已暂停或正在使用工作树".into());
        }
        let current = || {
            CheckoutRemoval::for_execution(&d.dir, cursor)
                .map_err(|_| "无法核对本机登记".to_string())
        };
        let Some(job) = current()? else {
            return Ok(None);
        };
        if action != "read" && key != job.key() {
            return Err("目标已变化，请刷新".into());
        }
        let ask = |message: &str| {
            live()
                && !message.contains(['\r', '\t'])
                && confirm_action(
                    &window,
                    &format!(
                        "工单 {}\n{message}\n允许联网复核 Hub 完工和 GitHub 合并记录。",
                        job.ticket()
                    ),
                    windows_sys::w!("确认永久删除范围"),
                )
                && live()
        };
        match action.as_str() {
            "read" => (),
            "enable" | "disable" => {
                job.choose(&d.dir, action == "enable", |msg| {
                    ask(&format!("完成后自动删除工作树。桌面主窗口可见时每分钟联网复核，执行前可取消。\n{msg}"))
                })
                .map_err(|_| "选择已变化，未更新")?;
            }
            "manual" | "automatic" => {
                let _guard = d.cleanup.try_lock().map_err(|_| "其他清理正在运行")?;
                let pin = GH_PIN.ok_or("缺少可信 GitHub 客户端，已保留")?;
                let worker = image().map_err(|_| "无法核验文件，已保留")?;
                let valid = || {
                    live()
                        && current().is_ok_and(|j| {
                            j.is_some_and(|j| j.key() == key && j.status() == "ready")
                        })
                };
                job.finish(&d.dir, &worker, action == "manual", &valid, pin, ask)
                    .map_err(|e| match e.to_string().as_str() {
                        "missing delivery"
                        | "no current delivery"
                        | "no deliveries"
                        | "completion changed" => "未确认当前工单已完成且合入目标，已保留",
                        "cancelled or shared" | "assignment changed" => {
                            "选择或归属变化，或工作树共享，已保留"
                        }
                        "untracked or ignored entry"
                        | "modified file"
                        | "staged changes"
                        | "missing file" => "存在改动或额外文件，已保留",
                        "target changed" | "delivery changed" | "preview expired" => {
                            "目标或交付已变化，已保留"
                        }
                        _ => "未能核实授权、交付或目录状态。请检查本地记录，完工状态不变",
                    })?;
            }
            _ => return Err("未知操作".into()),
        }
        Ok(current()?.map(|job| RemovalView {
            reason:if job.status()=="ready" && job.automatic(){SKIPPED.lock().unwrap().get(&job.key()).cloned()}else{None},
            key: job.key(),
            ticket: job.ticket().into(),
            description: job.description(),
            automatic: job.automatic(),
            phase: job.status().into(),
        }))
    })
    .await
    .map_err(|_| "检查中断".to_string())?
}

// An authenticated pull covers missed events and both completion sources.
// Reuse the same checks as a foreground request. Never open a confirmation
// dialog or process an unselected task from the timer.
pub fn timer(app: tauri::AppHandle) {
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(std::time::Duration::from_secs(60));
            let Some(window) = app.get_webview_window("main") else {
                continue;
            };
            let d = app.state::<Arc<Desktop>>();
            if d.job.lock().unwrap().quitting {
                break;
            }
            if !check(&window, &d) {
                continue;
            }
            let Ok(ids) = CheckoutRemoval::pending(&d.dir) else {
                continue;
            };
            for id in ids {
                if !check(&window, &d) {
                    break;
                }
                let Ok(Some(job)) = CheckoutRemoval::for_execution(&d.dir, id) else {
                    continue;
                };
                if job.automatic() && job.status() == "ready" {
                    let result = tauri::async_runtime::block_on(checkout_removal(
                        app.state::<Arc<Desktop>>(),
                        window.clone(),
                        id,
                        "automatic".into(),
                        job.key(),
                    ));
                    let mut skipped = SKIPPED.lock().unwrap();
                    skipped.remove(&job.key());
                    if let Err(reason) = result {
                        if skipped.len() >= 256 {
                            skipped.pop_first();
                        }
                        skipped.insert(job.key(), reason);
                    }
                }
            }
        }
    });
}
