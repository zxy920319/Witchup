use super::*;
use api::leftovers::{self, Output};
#[derive(Clone, Serialize)]
struct Tree {
    path: String,
    main: String,
    branch: String,
    locked: bool,
}
#[derive(Clone, Serialize)]
pub(super) struct Batch {
    revision: u64,
    outputs: Vec<Output>,
    trees: Vec<Tree>,
    partial: bool,
    #[serde(skip)]
    at: std::time::Instant,
    #[serde(skip)]
    generation: u64,
}
impl Batch {
    fn valid(&self, d: &Desktop, revision: u64) -> bool {
        self.revision == revision
            && self.at.elapsed().as_secs() < 270
            && self.generation == d.app_generation.load(std::sync::atomic::Ordering::Acquire)
    }
}
#[tauri::command]
pub async fn quick_sources(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    id: Option<i64>,
    position: Option<usize>,
    projects: bool,
    agents: bool,
    custom: bool,
    trees: bool,
    pick: bool,
) -> Result<Option<serde_json::Value>, ()> {
    let d = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mut s = d.cleanup.try_lock().map_err(|_| ())?;
        s.batch = None;
        let generation = d.app_generation.load(std::sync::atomic::Ordering::Acquire);
        let live = || {
            check(&window, &d)
                && generation == d.app_generation.load(std::sync::atomic::Ordering::Acquire)
        };
        if !live() {
            return Err(());
        }
        let mut roots = vec![];
        let mut partial = false;
        if projects || trees {
            if pick {
                let Some(root) = rfd::FileDialog::new()
                    .set_title("选择项目或 Git 主仓库")
                    .pick_folder()
                else {
                    return Ok(None);
                };
                roots.push(root)
            } else if let Some(id) = id {
                let catalog = witchup_core::discovery::catalog(&d.dir, id).map_err(|_| ())?;
                for (i, g) in catalog
                    .groups
                    .iter()
                    .enumerate()
                    .filter(|(_, g)| g.kind == "projects")
                {
                    if position.is_some_and(|p| p != i) {
                        continue;
                    }
                    if roots.len() >= 32 {
                        partial = true;
                        break;
                    }
                    let path = PathBuf::from(&g.path);
                    if !roots.contains(&path) {
                        roots.push(path)
                    }
                }
            }
        }
        let prompt = format!(
            "只读检查 {} 个项目和以下所选内容？\n{}{}{}{}\n只在本机列出候选，不会清理。\n{}",
            roots.len(),
            if projects { "构建产物 " } else { "" },
            if trees { "Git 工作树登记 " } else { "" },
            if agents {
                "及用户目录下 AI 工具的临时文件与日志"
            } else {
                ""
            },
            if custom {
                " 白名单目录顶层临时文件"
            } else {
                ""
            },
            roots
                .iter()
                .map(|p| p.display().to_string())
                .collect::<Vec<_>>()
                .join("\n")
        );
        if !live()
            || !confirm_action(&window, &prompt, windows_sys::w!("检查项目与 AI 遗留文件"))
            || !live()
        {
            return Ok(None);
        }
        let mut list = vec![];
        if trees {
            for root in &roots {
                if !live() {
                    return Err(());
                }
                if let Ok(rows) = witchup_core::review::registrations(root) {
                    for (path, branch, locked) in rows.into_iter().skip(1) {
                        list.push(Tree {
                            path,
                            main: root.display().to_string(),
                            branch,
                            locked,
                        })
                    }
                }
            }
        }
        let (outputs, truncated) = leftovers::collect(
            &d.dir,
            if projects { &roots } else { &[] },
            agents,
            custom,
            &live,
        )
        .map_err(|_| ())?;
        if !live() {
            return Err(());
        }
        s.revision += 1;
        let b = Batch {
            revision: s.revision,
            outputs,
            trees: list,
            partial: partial || truncated,
            at: std::time::Instant::now(),
            generation,
        };
        let response = serde_json::json!(&b);
        s.batch = Some(b);
        Ok(Some(response))
    })
    .await
    .map_err(|_| ())?
}
#[tauri::command]
pub async fn quick_outputs(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    revision: u64,
    indices: Vec<usize>,
) -> Result<Option<Vec<usize>>, ()> {
    let d = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let s = d.cleanup.try_lock().map_err(|_| ())?;
        let b = s.batch.as_ref().ok_or(())?;
        let live = || check(&window, &d) && b.valid(&d, revision);
        if !live()
            || indices.is_empty()
            || indices.len() > 60
            || indices
                .iter()
                .enumerate()
                .any(|(i, k)| *k >= b.outputs.len() || indices[..i].contains(k))
        {
            return Err(());
        }
        let worker = image().map_err(|_| ())?;
        let mut failed = vec![];
        let mut chunk = String::new();
        for i in &indices {
            let path = &b.outputs[*i].path;
            if chunk.encode_utf16().count() + path.encode_utf16().count() > 1550 {
                if !live()
                    || !confirm_action(
                        &window,
                        &chunk,
                        windows_sys::w!("确认隔离 · 仅在全部确认后执行"),
                    )
                {
                    return Ok(None);
                }
                chunk.clear()
            }
            if chunk.is_empty() {
                chunk.push_str("核对文件摘要并隔离以下文件？可在清理记录中恢复，不释放空间。\n")
            }
            chunk.push_str(path);
            chunk.push('\n')
        }
        if !live() || !confirm_action(&window, &chunk, windows_sys::w!("确认隔离")) {
            return Ok(None);
        }
        for i in indices {
            if !live() || b.outputs[i].hold(&d.dir, &worker, &live).is_err() {
                failed.push(i)
            }
        }
        Ok(Some(failed))
    })
    .await
    .map_err(|_| ())?
}
#[tauri::command]
pub async fn quick_tree(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    revision: u64,
    index: usize,
    ticket: String,
) -> Result<Option<(u64, u64)>, String> {
    let d = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let t = {
            let s = d.cleanup.try_lock().map_err(|_| "busy")?;
            let b = s
                .batch
                .as_ref()
                .filter(|b| b.valid(&d, revision))
                .ok_or("expired")?;
            b.trees
                .get(index)
                .filter(|t| !t.locked)
                .ok_or("locked")?
                .clone()
        };
        if ticket.len() > 60 || !check(&window, &d) {
            return Err("invalid".into());
        }
        tree_action(
            d,
            window,
            false,
            ticket,
            String::new(),
            Some((t.path.into(), t.main.into())),
        )
    })
    .await
    .map_err(|_| "interrupted")?
}
