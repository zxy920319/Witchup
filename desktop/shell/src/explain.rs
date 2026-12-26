use super::*;
use std::sync::atomic::{AtomicU64, Ordering};
use wumode_core::explanation::{
    Assessment, Facts,
    local::{Conversation, Endpoint, Model, Purpose, Settings, settings, settings_for},
};
#[derive(Default)]
pub(super) struct Panel {
    rotation: Mutex<()>,
    generation: AtomicU64,
    context: Mutex<Option<Arc<Conversation>>>,
    menu: Mutex<Option<(Purpose, Endpoint, Vec<Model>)>>,
}
impl Panel {
    pub(super) fn clear(&self) {
        self.rotate();
    }
    fn rotate(&self) -> u64 {
        // The returned generation belongs to this request even when another
        // panel invalidates it immediately. Never reload the next owner's ID.
        let _guard = self.rotation.lock().unwrap_or_else(|e| e.into_inner());
        let next = self.generation.fetch_add(1, Ordering::AcqRel) + 1;
        if let Ok(mut slot) = self.context.lock()
            && let Some(conversation) = slot.take()
        {
            conversation.clear()
        }
        if let Ok(mut menu) = self.menu.lock() {
            *menu = None
        }
        next
    }
    fn valid(&self, d: &Desktop, w: &tauri::WebviewWindow, generation: u64) -> bool {
        self.generation.load(Ordering::Acquire) == generation
            && w.label() == "main"
            && w.is_visible().unwrap_or(false)
            && d.job.lock().is_ok_and(|j| !j.paused && !j.quitting)
    }
}
#[derive(Serialize)]
pub struct Choice {
    endpoint: Endpoint,
    name: String,
    timeout: u64,
}
impl From<Settings> for Choice {
    fn from(s: Settings) -> Self {
        Self {
            endpoint: s.endpoint,
            name: s.model.name,
            timeout: s.timeout,
        }
    }
}
#[derive(serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    Config {
        #[serde(default)]
        purpose: Purpose,
    },
    Models {
        #[serde(default)]
        purpose: Purpose,
        endpoint: Endpoint,
    },
    Save {
        #[serde(default)]
        purpose: Purpose,
        generation: u64,
        index: usize,
        timeout: u64,
    },
    Select {
        id: i64,
    },
    Ask {
        generation: u64,
        question: String,
    },
}
#[derive(Serialize)]
#[serde(untagged)]
pub enum Response {
    Config(Option<Choice>),
    Models { generation: u64, names: Vec<String> },
    Selected { generation: u64, facts: Facts },
    Answer(Assessment),
    Cancelled,
}
#[tauri::command]
pub fn close_explanation(state: State<'_, Arc<Desktop>>, window: tauri::WebviewWindow) {
    if window.label() == "main" {
        state.explain.clear()
    }
}
#[tauri::command]
pub async fn explain_local(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    request: Request,
) -> Result<Response, ()> {
    if window.label() != "main" {
        return Err(());
    }
    let d = state.inner().clone();
    let p = &d.explain;
    let generation = match &request {
        Request::Save { generation, .. } | Request::Ask { generation, .. } => *generation,
        _ => p.rotate(),
    };
    tauri::async_runtime::spawn_blocking(move || handle(d, window, generation, request))
        .await
        .map_err(|_| ())?
}
fn handle(
    d: Arc<Desktop>,
    window: tauri::WebviewWindow,
    generation: u64,
    request: Request,
) -> Result<Response, ()> {
    let p = &d.explain;
    let valid = || p.valid(&d, &window, generation);
    let confirm = |msg: &str| {
        valid() && cleanup::confirm_action(&window, msg, "本机模型") && valid()
    };
    if !valid() {
        return Err(());
    }
    match request {
        Request::Config { purpose } => Ok(Response::Config(
            settings_for(&d.dir, purpose)
                .map_err(|_| ())?
                .map(Choice::from),
        )),
        Request::Models { purpose, endpoint } => {
            if !confirm(&format!(
                "为{}查询 127.0.0.1 端口 {} 的可用模型？不发送统计或问题，不使用登录凭据。",
                purpose.label(),
                endpoint.port
            )) {
                return Ok(Response::Cancelled);
            }
            let list = endpoint.models().map_err(|_| ())?;
            let names = list.iter().map(|m| m.name.clone()).collect();
            if !valid() {
                return Err(());
            }
            let mut slot = p.menu.lock().map_err(|_| ())?;
            if p.generation.load(Ordering::Acquire) != generation {
                return Err(());
            }
            *slot = Some((purpose, endpoint, list));
            Ok(Response::Models { generation, names })
        }
        Request::Save {
            purpose,
            index,
            timeout,
            ..
        } => {
            let (endpoint, model) = {
                let slot = p.menu.lock().map_err(|_| ())?;
                let (selected, menu, models) = slot.as_ref().ok_or(())?;
                if *selected != purpose {
                    return Err(());
                }
                (*menu, models.get(index).ok_or(())?.clone())
            };
            if !confirm(&format!(
                "将 {}（本机端口 {}，超时 {} 秒）仅用于{}？不更改其他用途的模型。",
                model.name,
                endpoint.port,
                timeout,
                purpose.label()
            )) {
                return Ok(Response::Cancelled);
            }
            if !endpoint.models().map_err(|_| ())?.contains(&model) || !valid() {
                return Err(());
            }
            let config = Settings {
                endpoint,
                model,
                timeout,
            };
            // Serialize publication with close and menu replacement. No
            // network request or native confirmation runs under this lock.
            let _guard = p.rotation.lock().map_err(|_| ())?;
            if p.generation.load(Ordering::Acquire) != generation {
                return Err(());
            }
            config.save_for(&d.dir, purpose).map_err(|_| ())?;
            p.generation.fetch_add(1, Ordering::AcqRel);
            *p.menu.lock().map_err(|_| ())? = None;
            Ok(Response::Config(Some(config.into())))
        }
        Request::Select { id } => {
            let conversation = Conversation::start(&d.dir, id).map_err(|_| ())?;
            let facts = conversation.facts;
            if !valid() {
                return Err(());
            }
            let mut slot = p.context.lock().map_err(|_| ())?;
            if p.generation.load(Ordering::Acquire) != generation {
                return Err(());
            }
            *slot = Some(Arc::new(conversation));
            Ok(Response::Selected { generation, facts })
        }
        Request::Ask { question, .. } => {
            if question.trim().is_empty()
                || question.encode_utf16().count() > 600
                || question
                    .chars()
                    .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
            {
                return Err(());
            }
            let ctx = p.context.lock().map_err(|_| ())?.clone().ok_or(())?;
            let config = settings(&d.dir).map_err(|_| ())?.ok_or(())?;
            let Facts::Inventory {
                files,
                bytes,
                allocated,
                excluded,
                links,
                offline,
                errors,
            } = ctx.facts
            else {
                return Err(());
            };
            let summary = format!(
                "文件 {files}，逻辑字节 {bytes}，分配字节 {}，排除 {excluded}，链接 {links}，离线 {offline}，错误 {errors}",
                allocated.map_or_else(|| "未知".into(), |n| n.to_string())
            );
            let mut declined = false;
            let response = ctx.ask_reviewed(&d.dir, &question, valid, |selected,input,until| {
                if selected != &config {return false;}
                let mut history=String::new();
                for turn in input.history {
                    let a=&turn.answer; let answer=format!("{} / {} / {} / {}",a.decision,a.evidence,a.limits,a.next);
                    history.push_str(&format!("此前问题 {}\n此前回答 {}\n",turn.question,answer));
                }
                declined = !confirm(&format!("仅本次发送给本机 {}（端口 {}，剩余 {} 秒）？服务可能向外转发，请核对后决定。\n{}\n{}本次问题 {}",config.model.name,config.endpoint.port,until.saturating_duration_since(std::time::Instant::now()).as_secs(),summary,history,input.question));
                !declined
            });
            if declined {
                return Ok(Response::Cancelled);
            }
            let result = response.map_err(|_| ())?;
            if !valid() {
                return Err(());
            }
            Ok(Response::Answer(result))
        }
    }
}
#[tauri::command]
pub async fn ticket_review(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    input: Option<String>,
) -> Result<Vec<wumode_core::explanation::local::ticket::Record>, String> {
    let d = state.inner().clone();
    if window.label() != "main" || !crate::product_enabled() {
        return Err("窗口不可用".into());
    }
    let generation = d.explain.rotate();
    tauri::async_runtime::spawn_blocking(move || {
        use wumode_core::explanation::local::ticket;
        let valid = || d.explain.valid(&d, &window, generation);
        if !valid() {
            return Err("已停止".to_owned());
        }
        let _guard = d.candidates.try_lock().map_err(|_| "请稍后再试")?;
        let rows = if let Some(source) = input {
            vec![
                ticket::review(
                    &d.dir,
                    &source,
                    |note| {
                        valid()
                            && cleanup::confirm_action(
                                &window,
                                note,
                                "单次本机工单审核",
                            )
                            && valid()
                    },
                    valid,
                )
                .map_err(|_| "未生成可核验报告。请检查输入、模型和历史，已有请求不会重复执行。")?,
            ]
        } else {
            ticket::history(&d.dir).map_err(|_| "历史不可用")?
        };
        if !valid() {
            return Err("已停止".to_owned());
        }
        Ok(rows)
    })
    .await
    .map_err(|_| "审核中断")?
}
#[test]
fn refresh_and_review_cannot_share_a_generation() {
    let p = Panel::default();
    let mut ids = std::thread::scope(|s| {
        let jobs: Vec<_> = (0..12).map(|_| s.spawn(|| p.rotate())).collect();
        jobs.into_iter()
            .map(|j| j.join().unwrap())
            .collect::<Vec<_>>()
    });
    ids.sort_unstable();
    assert_eq!(ids, (1..=12).collect::<Vec<_>>());
    p.clear();
    assert!(!ids.contains(&p.generation.load(Ordering::Acquire)));
}

#[tauri::command]
pub async fn space_panel(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    id: i64,
    path: String,
    folder: bool,
) -> Result<model_settings::space::Panel, &'static str> {
    if window.label() != "main" {
        return Err("changed");
    }
    let d = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        model_settings::space::panel(&d.dir, id, &path, folder).map_err(|_| "changed")
    })
    .await
    .map_err(|_| "changed")?
}
#[tauri::command]
pub async fn explain_space(
    details: State<'_, Arc<crate::choices::DetailIndex>>,
    index: State<'_, Arc<crate::choices::Index>>,
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    id: i64,
    path: String,
    folder: bool,
    choice: String,
) -> Result<model_settings::space::Record, &'static str> {
    let d = state.inner().clone();
    if window.label() != "main" {
        return Err("changed");
    }
    let details = details.inner().clone();
    let catalog = index.inner().clone();
    let generation = d.explain.rotate();
    tauri::async_runtime::spawn_blocking(move || {
        let _one = d.model_query.try_lock().map_err(|_| "busy")?;
        let active = || {
            d.explain.valid(&d, &window, generation)
                && d.job.lock().is_ok_and(|j| j.grant.is_none())
        };
        if !active() {
            return Err("changed");
        }
        let resource = || -> Option<serde_json::Value>{
            let parts=path.split(':').collect::<Vec<_>>();
            match parts.as_slice(){
                ["","docker-total",generation,position]=>d.docker.summary(generation.parse().ok()?,position.parse().ok()?),
                ["","docker",generation,position]=>d.docker.metadata(generation.parse().ok()?,position.parse().ok()?),
                ["","cache",key @ ("pip"|"uv"|"npm"|"pnpm")]=>Some(serde_json::json!({"开发工具默认缓存":key})),
                ["","agent",name]=>details.agents.lock().ok()?.iter().find(|row| row["name"].as_str()==Some(*name)).cloned().map(|row|serde_json::json!({"Agent 工具目录":row})),
                ["","git",position,item]=>{
                    let lock=details.git.lock().ok()?;
                    let (scan,group,items)=lock.as_ref()?;
                    if *scan!=id || *group!=position.parse::<usize>().ok()?{return None}
                    items.get(item.parse::<usize>().ok()?).cloned()
                }
                ["","group",position]=>{
                    let lock=catalog.lock().ok()?;
                    let (scan,items)=lock.as_ref()?;
                    if *scan!=id{return None}
                    let g=items.groups.get(position.parse::<usize>().ok()?)?;
                    let name=std::path::Path::new(&g.path).file_name().and_then(|v|v.to_str()).unwrap_or("扫描根目录");
                    Some(serde_json::json!({"名称":name,"分类":g.kind,"识别依据":g.marker,"索引文件数":g.files,"逻辑字节":g.bytes,"模型数":g.models,"工作流数":g.flows}))
                }
                _=>None,
            }
        };
        let data=if path.starts_with(':'){Some(resource().ok_or("changed")?)}else{None};
        let valid=||active() && (data.is_none()||resource()==data);
        model_settings::space::explain_selected(&d.dir, id, &path, folder, &choice, data.clone(),valid, |preview| {
            rfd::MessageDialog::new().set_parent(&window)
                .set_title(crate::language::text("核对本次空间地图分析与发送内容"))
                .set_description(crate::language::text(preview))
                .set_buttons(rfd::MessageButtons::OkCancel)
                .show()
                == rfd::MessageDialogResult::Ok
        })
    })
    .await
    .map_err(|_| "provider")?
}
