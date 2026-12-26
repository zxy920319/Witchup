use super::*;
use serde_json::Value;
use serde_json::json;
use wumode_core::meter;

#[derive(Default)]
pub(super) struct Watch {
    live: Option<meter::Tracking>,
    grant: i64,
    disconnected: bool,
    revoked: bool,
}

pub(super) fn revoke(job: &mut Job) {
    let old = std::mem::take(&mut job.tracking);
    if let Ok(mut w) = old.lock() {
        w.live = None;
        w.revoked = true;
    }
}

impl Watch {
    fn status(&self) -> Value {
        let Some(t) = &self.live else {
            return json!({"active":false,"disconnected":self.disconnected});
        };
        let mut status = t.status().clone();
        status["grant"] = self.grant.into();
        status
    }
}

fn run(d: &Desktop, q: &Value, path: Option<&std::path::Path>) -> Result<Value, String> {
    let state = {
        let j = d.job.lock().map_err(|_| "应用不可用")?;
        if j.paused || j.quitting || !product_enabled() {
            return Err("应用已暂停".into());
        }
        j.tracking.clone()
    };
    let action = q["action"].as_str().unwrap_or("");
    if matches!(action, "list" | "cancel") {
        return meter::execute(&d.dir, q, path);
    }
    let mut w = state.lock().map_err(|_| "跟踪已中断")?;
    if w.revoked {
        return Err("跟踪授权已失效".into());
    }
    match action {
        "track_status" => return Ok(w.status()),
        "track_start" => {
            if !q["harness"].is_null() && q["harness"] != "codex" {
                return Err("只支持本机 Codex JSONL".into());
            }
            if w.live.is_some() {
                return Err("请先停止当前跟踪".into());
            }
            let (live, mut report) = meter::Tracking::start(&d.dir, path.ok_or("请选择本机会话")?)?;
            let grant = report["version"].as_i64().ok_or("记录缺失")?;
            let weak = Arc::downgrade(&state);
            let dir = d.dir.clone();
            std::thread::Builder::new()
                .name("codex-meter".into())
                .spawn(move || {
                    loop {
                        std::thread::sleep(std::time::Duration::from_secs(2));
                        let Some(state) = weak.upgrade() else { break };
                        let Ok(mut w) = state.lock() else { break };
                        if w.grant != grant {
                            break;
                        }
                        let Some(live) = w.live.as_mut() else { break };
                        if live.tick(&dir).is_err() {
                            w.live = None;
                            w.disconnected = true;
                            break;
                        }
                    }
                })
                .map_err(|_| "无法启动跟踪")?;
            w.live = Some(live);
            w.grant = grant;
            w.disconnected = false;
            report["tracking"] = w.status();
            return Ok(report);
        }
        "track_stop" => {
            if q["grant"] != w.grant {
                return Err("跟踪对象已变化".into());
            }
            w.live = None;
            w.disconnected = false;
            return Ok(w.status());
        }
        "import" | "rebuild" | "analyze" if w.live.is_some() => {
            return Err("请先停止跟踪再导入或分析".into());
        }
        "analyze" => {
            drop(w);
            return meter::execute(&d.dir, q, path);
        }
        _ => {}
    }
    let mut report = meter::execute(&d.dir, q, path)?;
    if let Some(live) = &mut w.live {
        if action == "forget" && live.status()["session"] == q["session"] {
            w.live = None;
        } else if action == "correct" {
            live.update(&report);
        }
    }
    if report.is_object() {
        report["tracking"] = w.status();
    }
    Ok(report)
}

fn active(d: &Desktop) -> bool {
    product_enabled() && d.job.lock().is_ok_and(|j| !j.paused && !j.quitting)
}

pub(super) fn local(d: &Desktop, q: &Value) -> Result<Value, String> {
    if !active(d) {
        return Err("应用已暂停".into());
    }
    let path = match q["action"].as_str() {
        Some("import" | "rebuild" | "track_start") if q["selected"] == true => {
            q["path"].as_str().map(std::path::Path::new)
        }
        Some("analyze") if q["previewConfirmed"] != true => return Err("请先确认脱敏预览".into()),
        _ => None,
    };
    run(d, q, path)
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
    let selection = if matches!(
        request["action"].as_str(),
        Some("import" | "rebuild" | "track_start")
    ) {
        let Some(file) = rfd::AsyncFileDialog::new()
            .set_parent(&window)
            .set_title(crate::language::text(if request["action"] == "track_start" {
                "持续跟踪所选 Codex 会话 · 关窗后继续，停止或退出后结束"
            } else {
                "选择本机 Codex 会话 · 仅提取用量与事件类型"
            }))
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
    let desktop = d.clone();
    let value =
        tauri::async_runtime::spawn_blocking(move || run(&desktop, &request, selection.as_deref()))
            .await
            .map_err(|_| "用量读取已中断")??;
    visible()
        .then_some(value)
        .ok_or_else(|| "窗口已关闭".into())
}

#[cfg(test)]
mod tests {
    #[test]
    fn follow_one_live_file() -> wumode_core::Result<()> {
        use super::*;
        use std::{
            io::Write,
            time::{Duration, Instant},
        };
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("chosen.jsonl");
        let mut f = std::fs::File::create(&path)?;
        writeln!(
            f,
            "{}",
            json!({"type":"session_meta","payload":{"id":"fixture"}})
        )?;
        let d = Desktop::local(dir.path().to_owned());
        let frame = |q: Value| crate::service::local_frame(&d, &serde_json::to_vec(&q).unwrap());
        let epoch = frame(json!({"action":"start"})).epoch;
        let req =
            |request: Value| frame(json!({"action":"token_meter","epoch":epoch,"request":request}));
        let status = || req(json!({"action":"track_status"})).workspace.unwrap();
        let start = || {
            req(json!({"action":"track_start","selected":true,"path":path}))
                .workspace
                .unwrap()
        };
        let snapshot = req(json!({"action":"import","selected":true,"path":path}))
            .workspace
            .unwrap();
        assert_eq!(
            req(json!({"action":"track_start","session":snapshot["session"],"path":path})).code,
            "denied"
        );
        assert_eq!(status()["active"], false);
        let initial = start();
        let first = &initial["tracking"];
        assert_eq!(first["added"], Value::Null);
        assert_eq!(
            req(json!({"action":"track_start","selected":true,"path":path})).code,
            "denied"
        );
        let usage = |id: &str, n: u64| json!({"type":"event_msg","payload":{"type":"token_count","info":{"response_id":id,"last_token_usage":{"input_tokens":n,"output_tokens":0,"cached_input_tokens":0,"reasoning_output_tokens":0}}}});
        let before = Instant::now();
        writeln!(f, "{}", usage("a", 3000))?;
        writeln!(f, "{}", usage("a", 3000))?;
        writeln!(
            f,
            "{}",
            json!({"type":"turn_context","payload":{"turn_id":"second"}})
        )?;
        writeln!(
            f,
            "{}",
            json!({"type":"event_msg","payload":{"type":"exec_command_end","call_id":"c","exit_code":1}})
        )?;
        writeln!(f, "{}", usage("b", 2000))?;
        let wait = |check: &dyn Fn(&Value) -> bool| {
            let started = Instant::now();
            loop {
                let s = status();
                if check(&s) {
                    return s;
                }
                assert!(started.elapsed() < Duration::from_secs(8), "{s}");
                std::thread::sleep(Duration::from_millis(40));
            }
        };
        let s = wait(&|s| s["responses"] == 2);
        eprintln!(
            "append to visible {:?}, bytes including verified prefix {}",
            before.elapsed(),
            s["bytesRead"].as_u64().unwrap() - first["bytesRead"].as_u64().unwrap()
        );
        assert_eq!(s["added"], 5000);
        assert_eq!(s["failedTurns"], json!([2]));
        assert_eq!(s["tests"], 0);
        let idle = wait(&|v| v["checked"] != s["checked"]);
        assert_eq!(idle["bytesRead"], s["bytesRead"]);
        assert_eq!(idle["version"], s["version"]);
        let read = || req(json!({"action":"read"})).workspace.unwrap();
        let saved = read();
        let corrected=req(json!({"action":"correct","session":saved["session"],"version":saved["version"],"id":saved["rows"][0]["id"],"issue":"验证","category":"测试"})).workspace.unwrap();
        assert_eq!(corrected["tracking"]["testTokens"], 3000);
        assert_eq!(status()["added"], 5000);
        let stop = || req(json!({"action":"track_stop","grant":first["grant"]}));
        assert_eq!(stop().code, "ok");
        writeln!(f, "{}", usage("c", 100))?;
        std::thread::sleep(Duration::from_millis(2200));
        assert_eq!(read()["totals"]["total"], 5000);
        let again = start();
        assert_eq!(again["tracking"]["from"], 3);
        assert_eq!(stop().code, "denied");
        assert_eq!(status()["active"], true);
        assert_eq!(
            req(json!({"action":"forget","session":again["session"],"version":again["version"]}))
                .code,
            "ok"
        );
        assert_eq!(status()["active"], false);
        assert!(read().is_null());
        let _ = start();
        let next = frame(json!({"action":"restart","epoch":epoch})).epoch;
        writeln!(f, "{}", usage("d", 300))?;
        let stale = req(json!({"action":"track_status"}));
        assert_ne!(stale.code, "ok");
        assert!(stale.workspace.is_none());
        assert_eq!(
            frame(json!({"action":"token_meter","epoch":next,"request":{"action":"track_status"}}))
                .workspace
                .unwrap()["active"],
            false
        );
        std::thread::sleep(Duration::from_millis(2200));
        let fresh = Desktop::local(dir.path().to_owned());
        let final_view = local(&fresh, &json!({"action":"read"}))?;
        assert_eq!(final_view["totals"]["total"], 5100);
        assert_eq!(final_view["tracking"]["active"], false);
        Ok(())
    }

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
