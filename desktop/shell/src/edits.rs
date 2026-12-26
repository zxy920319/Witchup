use super::*;
use std::sync::atomic::{AtomicU64, Ordering};
use wumode_core::edits;
#[derive(Default)]
pub(super) struct Editor {
    generation: AtomicU64,
    draft: Mutex<Option<(u64, edits::Session)>>,
}
impl Editor {
    pub fn clear(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        if let Ok(mut draft) = self.draft.try_lock() {
            *draft = None
        }
    }
}
#[derive(serde::Deserialize)]
#[serde(rename_all = "lowercase", tag = "kind", deny_unknown_fields)]
pub enum Action {
    Inspect,
    Preview { key: [u8; 16], changes: Vec<String> },
    Apply { key: [u8; 16], after: Vec<String> },
    History,
    Original { key: [u8; 16], index: usize },
    Rollback { key: [u8; 16] },
}
#[derive(Serialize)]
pub struct View {
    draft: Option<edits::Draft>,
    original: Option<(String, String)>,
    note: Option<edits::Note>,
    history: Vec<edits::Note>,
}
#[tauri::command]
pub fn close_editor(state: State<Arc<Desktop>>) {
    state.editor.clear()
}
#[tauri::command]
pub async fn local_edits(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    action: Action,
) -> Result<View, String> {
    let d = state.inner().clone();
    let generation = d.editor.generation.load(Ordering::SeqCst);
    tauri::async_runtime::spawn_blocking(move || {
        run(&window, &d, action, generation)
            .map_err(|_| "操作未确认。请核对文件范围、内容、版本和恢复记录。".to_owned())
    })
    .await
    .map_err(|_| "操作中断")?
}
fn run(
    w: &tauri::WebviewWindow,
    d: &Desktop,
    a: Action,
    generation: u64,
) -> wumode_core::Result<View> {
    let live = || d.editor.generation.load(Ordering::SeqCst) == generation && cleanup::check(w, d);
    if !live() {
        return Err("unavailable".into());
    }
    let _guard = d.candidates.try_lock().map_err(|_| "busy")?;
    let _files = d.cleanup.try_lock().map_err(|_| "busy")?;
    let mut slot = d.editor.draft.try_lock().map_err(|_| "busy")?;
    if slot.as_ref().is_some_and(|(g, _)| *g != generation) {
        *slot = None
    }
    let ask = |verb: &str, names: &str| {
        live()
            && cleanup::confirm_action(
                w,
                &format!("{verb}\n{names}"),
                "确认本机文本操作",
            )
            && live()
    };
    let dir = &d.dir;
    let mut result = View {
        draft: None,
        original: None,
        note: None,
        history: vec![],
    };
    match a {
        Action::Inspect => {
            *slot = None;
            let paths = rfd::FileDialog::new().set_parent(w)
                .set_title(crate::language::text("选择同一目录下的文本文件，最多 12 个"))
                .pick_files()
                .ok_or("cancelled")?;
            let (session, draft) = edits::Session::inspect(dir, &paths, |n| {
                ask("允许读取这些文件并在本机显示正文？", n)
            })?;
            *slot = Some((generation, session));
            result.draft = Some(draft)
        }
        Action::Preview { key, changes } => {
            result.note = Some(
                slot.as_mut()
                    .ok_or("expired")?
                    .1
                    .preview(dir, key, changes)?,
            )
        }
        Action::Apply { key, after } => {
            result.note = Some(slot.take().ok_or("expired")?.1.apply(
                dir,
                key,
                &after,
                |n| ask("核对预览摘要后覆盖下列文件？将加密保存恢复副本。", n),
                live,
            )?);
        }
        Action::Rollback { key } => {
            *slot = None;
            result.note = Some(edits::rollback(
                dir,
                key,
                |n| ask("恢复以下文件的原内容？遇到后续修改将拒绝。", n),
                live,
            )?)
        }
        Action::Original { key, index } => {
            *slot = None;
            result.original = Some(edits::original(dir, key, index, |n| {
                ask("仅查看此文件写入前的备份原文？不会覆盖当前文件。", n)
            })?);
        }
        Action::History => result.history = edits::list(dir)?,
    }
    if !live() {
        *slot = None;
        return Err("expired".into());
    }
    Ok(result)
}
