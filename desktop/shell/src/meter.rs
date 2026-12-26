use super::*;
use serde_json::Value;
use wumode_core::meter;

fn active(d: &Desktop) -> bool {
    product_enabled() && d.job.lock().is_ok_and(|j| !j.paused && !j.quitting)
}

pub(super) fn local(d: &Desktop, q: &Value) -> Result<Value, String> {
    if !active(d) {
        return Err("应用已暂停".into());
    }
    let path = match q["action"].as_str() {
        Some("import" | "rebuild") if q["selected"] == true => {
            q["path"].as_str().map(std::path::Path::new)
        }
        Some("analyze") if q["previewConfirmed"] != true => return Err("请先确认脱敏预览".into()),
        _ => None,
    };
    meter::execute(&d.dir, q, path)
}

#[tauri::command]
pub async fn token_meter(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    request: Value,
) -> Result<Value, String> {
    let d = state.inner().clone();
    let visible =
        || window.label() == "worktrees" && window.is_visible().unwrap_or(false) && active(&d);
    if !visible() || request.get("path").is_some() {
        return Err("本机用量窗口不可用".into());
    }
    if request["action"] == "analyze" && request["previewConfirmed"] != true {
        return Err("请先确认脱敏预览".into());
    }
    let selection = if matches!(request["action"].as_str(), Some("import" | "rebuild")) {
        let Some(file) = rfd::AsyncFileDialog::new()
            .set_parent(&window)
            .set_title("选择本机 Codex 会话 · 仅提取用量与事件类型")
            .add_filter("Codex JSONL", &["jsonl"])
            .pick_file()
            .await
        else {
            return Ok(Value::Null);
        };
        Some(file.path().to_path_buf())
    } else {
        None
    };
    if !visible() {
        return Err("窗口已关闭".into());
    }
    let dir = d.dir.clone();
    let value = tauri::async_runtime::spawn_blocking(move || {
        meter::execute(&dir, &request, selection.as_deref())
    })
    .await
    .map_err(|_| "用量读取已中断")??;
    visible()
        .then_some(value)
        .ok_or_else(|| "窗口已关闭".into())
}

#[cfg(test)]
mod tests {
    #[test]
    fn headless_consent_epoch_and_reopen() -> wumode_core::Result<()> {
        use super::*;
        use serde_json::json;
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("test.jsonl");
        std::fs::write(
            &path,
            concat!(
                "{\"type\":\"session_meta\",\"payload\":{\"id\":\"example\"}}\n",
                "{\"type\":\"event_msg\",\"payload\":{\"type\":\"token_count\",\"info\":{\"response_id\":\"first\",\"last_token_usage\":{\"input_tokens\":100,\"output_tokens\":20,\"cached_input_tokens\":80,\"reasoning_output_tokens\":5}}}}\n"
            ),
        )?;
        let d = Desktop::local(tmp.path().to_owned());
        let epoch = crate::service::local_frame(&d, br#"{"action":"start"}"#).epoch;
        let req = |request: Value| {
            crate::service::local_frame(
                &d,
                &serde_json::to_vec(
                    &json!({"action":"token_meter","epoch":epoch,"request":request}),
                )
                .unwrap(),
            )
        };
        assert_eq!(req(json!({"action":"import","path":path})).code, "denied");
        let s = req(json!({"action":"import","path":path,"selected":true}))
            .workspace
            .unwrap();
        assert_eq!(s["totals"]["total"], 120);
        assert!(
            req(json!({"action":"analyze","session":s["session"],"version":s["version"]}))
                .workspace
                .is_none()
        );
        let q = json!({"action":"correct","session":s["session"],"version":s["version"],"id":s["rows"][0]["id"],"issue":"验证","category":"测试"});
        assert_eq!(req(q.clone()).code, "ok");
        assert_eq!(req(q).code, "denied");
        crate::service::local_frame(
            &d,
            json!({"action":"restart","epoch":epoch})
                .to_string()
                .as_bytes(),
        );
        assert!(req(json!({"action":"read"})).workspace.is_none());
        let d = Desktop::local(tmp.path().to_owned());
        assert_eq!(
            local(&d, &json!({"action":"read"}))?["rows"][0]["issue"],
            "验证"
        );
        Ok(())
    }
}
