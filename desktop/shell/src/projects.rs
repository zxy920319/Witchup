use super::*;
use witchup_core::{
    projects::{self, Query, Revision},
    saved,
};
#[derive(serde::Deserialize)]
#[serde(rename_all = "lowercase", tag = "kind", deny_unknown_fields)]
pub enum Action {
    List,
    Save {
        rev: Option<Revision>,
        name: String,
        root: [u8; 16],
    },
    Archive {
        rev: Revision,
    },
    Search {
        query: Query,
    },
}
#[derive(Serialize)]
pub struct View {
    items: Vec<projects::Project>,
    choices: Vec<saved::Choice>,
    page: Option<projects::Page>,
}
#[tauri::command]
pub async fn project_index(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    action: Action,
) -> Result<View, String> {
    let d = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || run(&window, &d, action))
        .await
        .map_err(|_| "操作中断")?
}
fn run(w: &tauri::WebviewWindow, d: &Desktop, action: Action) -> Result<View, String> {
    let _guard = d.candidates.try_lock().map_err(|_| "请稍后重试")?;
    let visible =
        || crate::product_enabled() && w.label() == "main" && w.is_visible().unwrap_or(false);
    if !visible() {
        return Err("窗口不可用".into());
    }
    let ask = |op: &str, name: &str, path: &str| {
        visible()
            && cleanup::confirm_action(
                w,
                &format!("{op}\n{name}\n{path}"),
                windows_sys::w!("确认本机项目操作"),
            )
            && visible()
    };
    let mut page = None;
    let dir = &d.dir;
    match action {
        Action::List => {}
        Action::Save { rev, name, root } => {
            projects::update(dir, rev, Some((name, root)), |n, p| {
                ask("保存此项目登记？不自动授予文件权限。", n, p)
            })
            .map_err(|_| "未登记，请检查名称、版本与所选目录")?;
        }
        Action::Archive { rev } => {
            projects::update(dir, Some(rev), None, |n, p| ask("归档项目？", n, p))
                .map_err(|_| "未归档，请刷新并核对版本")?;
        }
        Action::Search { query } => {
            page = Some(
                projects::query(dir, query, |n, p| {
                    ask("仅本次查询此目录的文件索引与差量？", n, p)
                })
                .map_err(|_| "未授权或当前快照与项目范围不一致")?,
            );
        }
    }
    let items = projects::list(dir).map_err(|_| "读取登记失败")?;
    let choices = saved::list(dir).map_err(|_| "读取目录失败")?;
    if !visible() {
        return Err("窗口不可用".into());
    }
    Ok(View {
        items,
        choices,
        page,
    })
}
