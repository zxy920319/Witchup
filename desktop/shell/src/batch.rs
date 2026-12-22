use super::*;
use api::leftovers::{self, Output};
#[derive(Clone, Serialize)]
struct Tree {
    path: String,
    main: String,
    branch: String,
    locked: bool,
    bytes: Option<u64>,
    incomplete: bool,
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
    docker: Option<bool>,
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
            } else if let Some(id) = id.filter(|_| projects || position.is_some()) {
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
        let repos = if trees && !pick && position.is_none() {
            witchup_core::discovery::repository_hints(&d.dir).map_err(|_| ())?
        } else {
            roots.clone()
        };
        let docker = docker.unwrap_or(false);
        let mut scopes = vec![];
        if projects {
            scopes.push(format!("{} 个项目的构建产物", roots.len()))
        }
        if trees {
            scopes.push(format!(
                "{} 个仓库的当前 Git 登记和附加工作树文件大小（{}）",
                repos.len(),
                if pick || position.is_some() {
                    "指定项目"
                } else {
                    "含历史扫描发现的仓库"
                }
            ))
        }
        if agents {
            scopes.push("用户目录下 AI 工具的临时文件与日志".into())
        }
        if custom {
            scopes.push("白名单目录顶层临时文件".into())
        }
        if docker {
            scopes.push("通过已核验的 Docker 工具读取本机容器、镜像、卷与容量，不连接远端".into())
        }
        let prompt = format!(
            "只读检查以下内容？不会清理或修改文件。\n\n{}",
            scopes.join("\n")
        );
        if !live()
            || !confirm_action(&window, &prompt, windows_sys::w!("检查项目与 AI 遗留文件"))
            || !live()
        {
            return Ok(None);
        }
        let mut list = vec![];
        let mut seen = std::collections::HashSet::new();
        if trees {
            for root in &repos {
                if !live() {
                    return Err(());
                }
                if let Ok(rows) = witchup_core::review::registrations(root) {
                    for (path, branch, locked) in rows.into_iter().skip(1) {
                        if !seen.insert(path.to_lowercase()) {
                            continue;
                        }
                        let usage = witchup_core::review::tree_usage(
                            std::path::Path::new(&path),
                            root,
                            &d.dir,
                            &live,
                        )
                        .ok();
                        list.push(Tree {
                            bytes: usage.map(|u| u.0),
                            incomplete: usage.is_none_or(|u| u.1),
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
        list.sort_by_key(|t| std::cmp::Reverse(t.bytes));
        s.revision += 1;
        let b = Batch {
            revision: s.revision,
            outputs,
            trees: list,
            partial: partial || truncated,
            at: std::time::Instant::now(),
            generation,
        };
        let mut response = serde_json::json!(&b);
        if docker && live() {
            response["docker"] = serde_json::json!(
                crate::docker::read_snapshot(&d, &window, false)
                    .ok()
                    .flatten()
            )
        }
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

#[tauri::command]
pub async fn quick_local_trees(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    revision: u64,
    indices: Vec<usize>,
    allow_unmerged: bool,
) -> Result<Option<Vec<bool>>, ()> {
    use witchup_core::review::{Selection, TreeHold};
    let d = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move||{
 let s=d.cleanup.try_lock().map_err(|_|())?;
 let batch=s.batch.as_ref().ok_or(())?;
 let live=||check(&window,&d)&&batch.valid(&d,revision);
 if !live()||indices.is_empty()||indices.len()>20{return Err(())}
 let mut paths=vec![];
 for (n,i) in indices.iter().enumerate(){
 let row=batch.trees.get(*i).filter(|t|!t.locked && t.bytes.is_some()).ok_or(())?;
 if indices[..n].contains(i){return Err(())}
 paths.push(row.path.as_str())
 }
 let warning=if allow_unmerged{"包括未合入 main 的分支，暂存后原路径不可用。"}else{"只处理已合入 main 的分支。"};
 let prompt=format!("确认以下工作树已停用，核对内容后批量暂存符合条件的目录？\n{warning}保留分支和文件，可恢复，不释放空间。跳过有改动、受保护或无法核验的目录。\n{}",paths.join("\n"));
 if !confirm_action(&window,&prompt,windows_sys::w!("确认暂存工作树"))||!live(){return Ok(None)}
 let image=image().map_err(|_|())?;
 let mut done=vec![];
 for i in indices{
 let t=&batch.trees[i];
 let run=||->witchup_core::Result<()>{
 let selected=Selection::finished(std::path::Path::new(&t.path),true)?;
 let repo=Selection::finished(std::path::Path::new(&t.main),true)?;
 TreeHold::prepare_manual(selected,repo,&d.dir,&image,&live,allow_unmerged)?.apply(&live)
 };
 done.push(live()&&run().is_ok())
 }
 Ok(Some(done))
 }).await.map_err(|_|())?
}
