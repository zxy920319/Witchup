use super::*;
use serde_json::json;

fn visible_panel(window: &tauri::WebviewWindow) -> bool {
    matches!(window.label(), "main" | "worktrees")
        && window.is_visible().unwrap_or(false)
        && product_enabled()
}
fn now() -> u64 {
    std::time::UNIX_EPOCH
        .elapsed()
        .unwrap_or_default()
        .as_secs()
}

pub(crate) fn update_decision(d: &Desktop, token: &str, action: &str) -> Result<Value, ()> {
    if !active(d) {
        return Err(());
    }
    sources::decisions::update(&d.dir, token, action, now()).map_err(|_| ())
}

// The desk palette only receives decisions, not the underlying workspace.
fn projection(d: &Desktop, source: &str) -> Result<Value, ()> {
    if !active(d) {
        return Err(());
    }
    let snapshot = if source == "trees" {
        let mut snapshot = json!({});
        sources::decisions::attach(&d.dir, "trees", &mut snapshot, now()).map_err(|_| ())?;
        snapshot
    } else {
        read(d, source).map_err(|_| ())?
    };
    if !active(d) || !snapshot["decisions"].is_array() {
        return Err(());
    }
    Ok(
        json!({"decisions":snapshot["decisions"],"partial":snapshot["partial"],"scope":snapshot["scope"]}),
    )
}

#[tauri::command]
pub async fn decision_read(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    source: String,
) -> Result<Value, ()> {
    if !visible_panel(&window) {
        return Err(());
    }
    let d = state.inner().clone();
    let result = tauri::async_runtime::spawn_blocking(move || projection(&d, &source))
        .await
        .map_err(|_| ())??;
    visible_panel(&window).then_some(result).ok_or(())
}
#[tauri::command]
pub async fn decision_mark(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    token: String,
    action: String,
) -> Result<Value, ()> {
    if !visible_panel(&window) {
        return Err(());
    }
    let d = state.inner().clone();
    let marker = token.clone();
    let result =
        tauri::async_runtime::spawn_blocking(move || update_decision(&d, &marker, &action))
            .await
            .map_err(|_| ())??;
    if !visible_panel(&window) {
        return Err(());
    }
    // Synchronize only opaque preferences. Never pass the project or title
    // between windows, and don't refresh remote sources implicitly.
    let payload = json!({"token":token,"flags":result});
    for label in ["main", "worktrees"] {
        if let Some(other) = window.app_handle().get_webview_window(label) {
            let _ = other.eval(format!(
                "window.dispatchEvent(new CustomEvent('wumode-decision',{{detail:{payload}}}))"
            ));
        }
    }
    Ok(result)
}

#[tauri::command]
pub async fn decision_open(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    source: String,
    token: String,
    target: String,
) -> Result<String, ()> {
    if !visible_panel(&window) {
        return Err(());
    }
    let d = state.inner().clone();
    // Require a fresh decision for the same actor, revision and target. The
    // webview supplies only opaque selectors, never a URL, request or path.
    let (route, value) = tauri::async_runtime::spawn_blocking(move || {
        let data = projection(&d, &source).ok()?;
        let group = data["decisions"]
            .as_array()?
            .iter()
            .find(|row| row["token"] == token)?;
        let item = group["targets"]
            .as_array()?
            .iter()
            .find(|row| row["id"] == target)?;
        let route = group["route"].as_str()?;
        let value = match route {
            "pr" => item["url"]
                .as_str()
                .filter(|s| sources::github_pr(s))?
                .to_owned(),
            "task" => item["request"].as_str()?.to_owned(),
            "board" => sources::sessions::board(
                &d.dir,
                data["scope"].as_str()?,
                item["projectId"].as_str()?,
                item["ticket"].as_str().unwrap_or(""),
            )?,
            "budget" => String::new(),
            _ => return None,
        };
        Some((route.to_owned(), value))
    })
    .await
    .map_err(|_| ())?
    .ok_or(())?;
    if !visible_panel(&window) || !active(&state) {
        return Err(());
    }
    match route.as_str() {
        "pr" | "board" => open_verified(&value)?,
        "task" => show_request(&window, &value)?,
        "budget" => {}
        _ => return Err(()),
    }
    Ok(route)
}
