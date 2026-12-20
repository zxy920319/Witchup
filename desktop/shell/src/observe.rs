use super::*;
use std::sync::atomic::{AtomicU64, Ordering};
use witchup_core::observer::home;
use witchup_core::observer::{Choice, Menu as Targets, Reading, Watch};
#[derive(Default)]
pub(super) struct Panel {
    generation: AtomicU64,
    slot: Mutex<Option<(u64, Selection)>>,
}
enum Selection {
    Menu(Targets),
    Watching(Box<Watch>),
    Home(home::Session),
}
impl Panel {
    pub fn stop(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        if let Ok(mut slot) = self.slot.try_lock() {
            *slot = None
        }
    }
}
fn token<'de, D: serde::Deserializer<'de>>(input: D) -> Result<String, D::Error> {
    let value = <String as serde::Deserialize>::deserialize(input)?;
    if value.len() != 64
        || !value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(serde::de::Error::custom("invalid observation target"));
    }
    Ok(value)
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields, tag = "action")]
pub enum Action {
    #[serde(rename = "vault.list")]
    List {},
    #[serde(rename = "home.open")]
    Home { input: String, cpu: bool },
    #[serde(rename = "home.device")]
    Device {
        #[serde(deserialize_with = "token")]
        token: String,
    },
    #[serde(rename = "home.revoke")]
    Revoke {
        #[serde(deserialize_with = "token")]
        token: String,
    },
    #[serde(rename = "home.summary")]
    Read {
        #[serde(deserialize_with = "token")]
        token: String,
    },
    #[serde(rename = "vault.project")]
    Select {
        report: Option<String>,
        #[serde(deserialize_with = "token")]
        token: String,
    },
    #[serde(rename = "vault.summary")]
    Poll {
        #[serde(deserialize_with = "token")]
        token: String,
    },
}
#[derive(Serialize)]
pub struct View {
    choices: Vec<Choice>,
    reading: Option<Reading>,
    home: Option<home::Stats>,
    device: Option<String>,
    summaries: Vec<home::Stats>,
    assessment: Option<witchup_core::explanation::Assessment>,
}
#[tauri::command]
pub fn stop_observing(state: State<Arc<Desktop>>) {
    state.observer.stop()
}
#[tauri::command]
pub async fn observe_local(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    request: Action,
) -> Result<View, String> {
    let d = state.inner().clone();
    if matches!(request, Action::List {} | Action::Home { .. }) {
        d.observer.stop()
    }
    let generation = d.observer.generation.load(Ordering::Acquire);
    tauri::async_runtime::spawn_blocking(move || {
        run(&window, &d, request, generation)
            .map_err(|_| "观察已停止。请核对项目登记、目录身份和已完成的扫描。".to_owned())
    })
    .await
    .map_err(|_| "读取中断")?
}
fn run(w: &tauri::WebviewWindow, d: &Desktop, a: Action, g: u64) -> witchup_core::Result<View> {
    let valid = || {
        crate::product_enabled()
            && w.label() == "main"
            && w.is_visible().unwrap_or(false)
            && d.observer.generation.load(Ordering::Acquire) == g
            && d.job.lock().is_ok_and(|j| !j.paused && !j.quitting)
    };
    let mut slot = d.observer.slot.try_lock().map_err(|_| "busy")?;
    if !valid() {
        return Err("inactive".into());
    }
    let mut view = View {
        choices: vec![],
        reading: None,
        home: None,
        device: None,
        summaries: vec![],
        assessment: None,
    };
    let prev = slot.take().filter(|(id, _)| *id == g).map(|(_, x)| x);
    let next = match (a, prev) {
        (Action::List {}, _) => {
            let m = Targets::open(&d.dir)?;
            view.choices = m.list();
            Selection::Menu(m)
        }
        (Action::Select { token, report }, Some(Selection::Menu(m))) => {
            let _guard = d.candidates.try_lock().map_err(|_| "busy")?;
            let sample = report
                .as_deref()
                .map(witchup_core::observer::report::Report::parse)
                .transpose()?;
            let scope = sample.as_ref().map(|r| r.scope()).unwrap_or_default();
            let mut watch=m.select_report(&d.dir,&token,sample,|name,path|valid()&&cleanup::confirm_action(w,&format!("{scope}仅在此窗口读取该本机项目的扫描汇总，最多 120 秒？不启动扫描，不读取正文或外发。\n{name}\n{path}"),windows_sys::w!("确认项目观察"))&&valid())?;
            view.reading = watch.poll(&d.dir, &token, valid)?;
            Selection::Watching(Box::new(watch))
        }
        (Action::Poll { token }, Some(Selection::Watching(mut watch))) => {
            view.reading = watch.poll(&d.dir, &token, valid)?;
            Selection::Watching(watch)
        }
        (Action::Home { input, cpu }, _) => {
            let session = home::Session::open(&input, cpu, |scope| {
                valid()
                    && cleanup::confirm_action(
                        w,
                        &format!(
                            "仅允许在此窗口读取下列离线样本汇总，最多 120 秒？不连接设备或写入磁盘。\n{scope}"
                        ),
                        windows_sys::w!("确认离线观察"),
                    )
                    && valid()
            })?;
            view.choices = session.list();
            Selection::Home(session)
        }
        (Action::Revoke { token }, Some(Selection::Home(mut session))) => {
            session.revoke(&token)?;
            view.choices = session.list();
            if view.choices.is_empty() {
                return Ok(view);
            }
            Selection::Home(session)
        }
        (Action::Device { token }, Some(Selection::Home(session))) => {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_secs();
            view.summaries = session.device_summary(&token, now)?;
            view.assessment = Some(home::interpret(&view.summaries, true, now));
            view.choices = session.list();
            Selection::Home(session)
        }
        (Action::Read { token }, Some(Selection::Home(session))) => {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_secs();
            let stats = session.read(&token, now)?;
            view.assessment = Some(home::interpret(std::slice::from_ref(&stats), false, now));
            view.home = Some(stats);
            view.choices = session.list();
            Selection::Home(session)
        }
        _ => return Err("unknown selection".into()),
    };
    if !valid() {
        return Err("cancelled".into());
    }
    if let Selection::Home(ref session) = next {
        view.device = Some(session.device_token().ok_or("expired")?);
    }
    *slot = Some((g, next));
    Ok(view)
}

#[cfg(test)]
#[test]
fn rejects_invalid_observation_before_collection() {
    use serde_json::json;
    let valid = "a".repeat(64);
    for action in [
        "vault.project",
        "vault.summary",
        "home.summary",
        "home.revoke",
        "home.device",
    ] {
        assert!(serde_json::from_value::<Action>(json!({"action":action,"token":valid})).is_ok());
        for bad in [
            json!(""),
            json!("a".repeat(63)),
            json!("a".repeat(65)),
            json!("G".repeat(64)),
            json!(123),
            json!(false),
            json!({"path":"x"}),
        ] {
            assert!(
                serde_json::from_value::<Action>(json!({"action":action,"token":bad})).is_err()
            );
        }
    }
    for bad in [
        json!({"action":"vault.list","device":"other"}),
        json!({"action":"shell","token":valid}),
        json!({"action":"vault.project","token":valid,"path":"x"}),
    ] {
        assert!(serde_json::from_value::<Action>(bad).is_err());
    }
}
