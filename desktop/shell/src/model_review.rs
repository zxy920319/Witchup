use super::*;
use witchup_core::models::review;
#[derive(serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    Catalog { input: String },
    Workflow { input: String },
    Read { entry: i64 },
    Note { entry: i64, input: String },
}
#[derive(Serialize)]
#[serde(untagged)]
pub enum Answer {
    Changed(bool),
    Links(Vec<review::Link>),
    Detail(review::Detail),
}
#[tauri::command]
pub async fn model_review(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    id: i64,
    request: Request,
) -> Result<Answer, ()> {
    let d = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let valid = || {
            window.label() == "main"
                && window.is_visible().unwrap_or(false)
                && d.job.lock().is_ok_and(|j| !j.paused && !j.quitting)
        };
        if !valid() {
            return Err(());
        }
        let confirm = |msg: &str| {
            valid()
                && cleanup::confirm_action(&window, msg, windows_sys::w!("本机模型记录"))
                && valid()
        };
        let answer = match request {
            Request::Catalog { input } => review::import(&d.dir, &input, |n| {
                confirm(&format!(
                    "使用这 {n} 项替换本机建议目录？不会下载模型或访问链接。"
                ))
            })
            .map(Answer::Changed),
            Request::Workflow { input } => review::analyze(&d.dir, id, &input).map(Answer::Links),
            Request::Read { entry } => review::detail(&d.dir, id, entry).map(Answer::Detail),
            Request::Note { entry, input } => {
                let action = if input.trim().is_empty() {
                    "清除"
                } else {
                    "保存或替换"
                };
                review::benchmark(&d.dir, id, entry, &input, |name| {
                    confirm(&format!("仅在本机{action}以下扫描项的实测记录？\n{name}"))
                })
                .map(Answer::Changed)
            }
        }
        .map_err(|_| ())?;
        if !valid() {
            return Err(());
        }
        Ok(answer)
    })
    .await
    .map_err(|_| ())?
}
