use super::*;
use wumode_core::saved::{self, Choice};

#[derive(serde::Serialize)]
pub struct DriveChoice {
    #[serde(flatten)]
    disk: saved::disks::Disk,
    mft: bool,
}
#[tauri::command]
pub async fn list_disks(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
) -> Result<Vec<DriveChoice>, String> {
    if !visible(&window) {
        return Err("窗口不可用".into());
    }
    let d = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mft = MFT_PIN.is_some()
            && WORKER_CERT.is_some()
            && std::env::current_exe()
                .is_ok_and(|exe| exe.with_file_name("WuMode-MFT.exe").is_file());
        saved::disks::list(&d.dir)
            .into_iter()
            .map(|disk| DriveChoice { disk, mft })
            .collect()
    })
    .await
    .map_err(|_| "无法读取磁盘容量".into())
}

#[tauri::command]
#[allow(clippy::too_many_arguments)] // Flat Tauri arguments preserve the disk-only command.
pub async fn scan_disks(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    selection: Vec<(char, String)>,
    quick: Option<bool>,
    mft: Option<bool>,
    extra: Option<Vec<[u8; 16]>>,
    minimum: Option<u64>,
    collection: Option<String>,
    hash: bool,
    reconcile: bool,
) -> Result<bool, String> {
    let d = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move||{
        let _guard=d.candidates.try_lock().map_err(|_|"请先完成当前本机确认")?;
        if !visible(&window)||reconcile||hash{return Err("扫描设置不可用".into())}
        let image=worker_image().map_err(|_|"文件组件未验证")?;
        let mut roots=vec![];
        if !selection.is_empty(){roots.extend(saved::disks::selected(&d.dir,&selection,hash).map_err(|_|"磁盘已断开或发生变化，请刷新后重选")?.into_iter().map(|(_,g)|g));}
        let minimum=minimum.unwrap_or(0);
        let mode=if reconcile{"读取文件内容查重并增量复核一次"}else if hash{"读取文件内容查重"}else{"仅统计文件信息，不读取文件内容"};
        let tracked=extra.clone().unwrap_or_default();if let Some(ids)=extra.filter(|x|!x.is_empty()){
          let mut declined=false;
          let batch=saved::batch(&d.dir,&ids,hash,|name|{
            declined=!visible(&window)||!cleanup::confirm_action(&window,&format!("本次允许扫描 {name}？\n{mode}"),windows_sys::w!("确认额外目录"));!declined
          });
          if declined{return Ok(false)}
          roots.extend(batch.map_err(|_|"额外目录重叠或已失效，请重新选择")?);
        }
        if quick==Some(false) && collection.is_none(){return Err("不支持此扫描方式".into())}
        let full_inventory=collection.is_none();
        if let Some(kind)=collection{
          if !selection.is_empty() || !matches!(kind.as_str(),"models"|"flows") || (kind=="flows" && hash){return Err("目录类型无效".into())}
          roots=roots.into_iter().map(|g|g.collection(kind=="models")).collect();
        }
        let grant=Grant::combine(roots,minimum).map_err(|_|"请核对扫描范围，已选整盘时无需重复选择盘内目录")?;
        let grant=grant.quick().map_err(|_|"仅支持元数据扫描")?;
        let names=grant.ranges().join("\n");
        if !visible(&window)||!cleanup::confirm_action(&window,&format!("合并扫描以下位置？\n{names}\n{mode}。查重下限 {minimum} MiB。跳过受保护位置和链接，不会修改文件。"),windows_sys::w!("确认磁盘扫描"))||!visible(&window){return Ok(false)}
        let grant = if mft.unwrap_or(false) {
            if selection.len()!=1 || !full_inventory || grant.ranges().len()!=1 || !visible(&window){return Err("MFT 仅限单个本地磁盘".into())}
            if let (Some(pin),Some(cert))=(MFT_PIN,WORKER_CERT)
                && cleanup::confirm_action(&window,&format!("本次允许读取 {} 盘无文件名的 USN 变更记录并复用本地索引吗？无法复用时，独立组件可请求管理员权限读取整卷 NTFS 文件名、编号、属性与大小，包括私密及无访问权目录的元数据。仅在本地保存普通权限允许的盘点结果和编号。拒绝或失败则使用普通快速盘点。",selection[0].0),windows_sys::w!("可选的 MFT 盘点")) {
                grant.allow_mft(pin,cert).map_err(|_|"MFT 范围无效")?
            } else {grant}
        } else if full_inventory && grant.ranges().len() == 1 && visible(&window)
            && cleanup::confirm_action(&window,"本次允许读取所在卷的无文件名 USN 变更记录吗？记录包含所选目录以外的文件和父目录编号。仅保存授权范围内的索引和编号。拒绝则按原范围完整盘点。",windows_sys::w!("可选的 NTFS 增量盘点")) {
            grant.allow_journal()
        } else { grant };
        if !visible(&window) {return Ok(false)}
        begin_combined(&d,image,grant,reconcile,tracked)
    }).await.map_err(|_|"扫描准备中断")?
}

fn visible(window: &tauri::WebviewWindow) -> bool {
    crate::product_enabled() && window.label() == "main" && window.is_visible().unwrap_or(false)
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "lowercase", tag = "kind", deny_unknown_fields)]
pub enum Action {
    List,
    Export,
    Import,
    Add,
    Remove { id: [u8; 16] },
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct FolderBackup {
    version: u8,
    paths: Vec<String>,
}

fn parse_backup(data: &[u8]) -> Result<Vec<String>, String> {
    let error = "请使用 WuMode 导出的本地目录备份（最多 512 项）";
    let backup: FolderBackup = serde_json::from_slice(data).map_err(|_| error)?;
    if data.len() > 4194304
        || backup.version != 1
        || !(1..=saved::MAX_CHOICES).contains(&backup.paths.len())
        || backup.paths.iter().any(|s| {
            let b = s.as_bytes();
            b.len() < 3
                || !b[0].is_ascii_alphabetic()
                || &b[1..3] != b":\\"
                || s[2..].contains([':', '/'])
                || s.encode_utf16().count() > 1400
                || s.split('\\').any(|p| matches!(p, "." | ".."))
                || s.chars().any(|c| {
                    c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
                })
        })
    {
        return Err(error.into());
    }
    Ok(backup.paths)
}

#[tauri::command]
pub async fn scan_choices(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    action: Action,
) -> Result<Vec<Choice>, String> {
    let d = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || edit(&d, &window, action))
        .await
        .map_err(|_| "读取中断")?
}
fn edit(d: &Desktop, w: &tauri::WebviewWindow, action: Action) -> Result<Vec<Choice>, String> {
    let _guard = d
        .candidates
        .try_lock()
        .map_err(|_| "请先完成当前本机确认")?;
    let list = || saved::list(&d.dir).map_err(|_| "无法读取目录设置".to_owned());
    if !visible(w) {
        return Err("窗口不可用".into());
    }
    match action {
        Action::List => {}
        Action::Export => {
            use std::io::Write;
            let paths = list()?
                .into_iter()
                .map(|r| r.label)
                .collect::<Option<Vec<_>>>()
                .ok_or("存在无法解密的目录，请先核对")?;
            if paths.is_empty() {
                return Err("尚无常用目录".into());
            }
            if !cleanup::confirm_action(
                w,
                &format!(
                    "以明文 JSON 保存 {} 条路径，可能包含用户名。请保存在可信位置。不会导出扫描记录、文件、巡检或授权。",
                    paths.len()
                ),
                windows_sys::w!("导出常用目录"),
            ) {
                return Err("已取消导出".into());
            }
            let Some(path) = rfd::FileDialog::new().set_parent(w)
                .set_file_name("WuMode-folders.json")
                .add_filter("JSON", &["json"])
                .save_file()
            else {
                return Err("已取消导出".into());
            };
            if !visible(w)
                || path
                    .extension()
                    .is_none_or(|x| !x.eq_ignore_ascii_case("json"))
            {
                return Err("请选择 JSON 文件".into());
            }
            let bytes = serde_json::to_vec_pretty(&FolderBackup { version: 1, paths })
                .map_err(|_| "无法编码目录")?;
            std::fs::File::create_new(path)
                .map_err(|_| "请选择新的文件名，已有文件不会覆盖")?
                .write_all(&bytes)
                .map_err(|_| "写入失败，请检查可用空间")?;
        }
        Action::Import => {
            use std::io::Read;
            let Some(path) = rfd::FileDialog::new().set_parent(w)
                .add_filter("JSON", &["json"])
                .pick_file()
            else {
                return Err("已取消导入".into());
            };
            let mut data = Vec::new();
            std::fs::File::open(path)
                .map_err(|_| "无法打开备份")?
                .take(4194305)
                .read_to_end(&mut data)
                .map_err(|_| "读取失败")?;
            let paths = parse_backup(&data)?;
            if !visible(w)
                || !cleanup::confirm_action(
                    w,
                    &format!(
                        "合并以下 {} 个目录？重复路径将跳过，不会覆盖原范围、启动扫描或恢复授权。\n{}",
                        paths.len(),
                        paths.join("\n")
                    ),
                    windows_sys::w!("导入常用目录"),
                )
                || !visible(w)
            {
                return Err("已取消导入".into());
            }
            saved::remember_all(
                &d.dir,
                &paths
                    .into_iter()
                    .map(std::path::PathBuf::from)
                    .collect::<Vec<_>>(),
            )
            .map_err(|_| "未导入。请核对目录是否可访问、身份是否变化及 512 项上限。原范围保留。")?;
        }
        Action::Add => {
            let Some(path) = rfd::FileDialog::new().set_parent(w)
                .set_title("选择常用扫描目录")
                .pick_folder()
            else {
                return list();
            };
            let name = path.to_str().ok_or("目录名称无效")?;
            if !visible(w) || name.chars().any(char::is_control) {
                return Err("目录不可用".into());
            }
            if cleanup::confirm_action(
                w,
                &format!(
                    "为当前 Windows 用户保存以下目录？仅保存选择，不自动扫描。手动扫描需逐次确认，定时扫描须另行授权。\n{name}"
                ),
                windows_sys::w!("保存扫描目录"),
            ) && visible(w)
            {
                saved::remember(&d.dir, &path)
                    .map_err(|_| "保存失败。请检查目录身份、保护范围和 512 项上限。")?;
            }
        }
        Action::Remove { id } => {
            let item = list()?
                .into_iter()
                .find(|r| r.id == id)
                .ok_or("记录已失效")?;
            if cleanup::confirm_action(
                w,
                &format!(
                    "从常用扫描范围移除这个目录？关联巡检将停用，项目观察可能需要重新绑定，涉及此目录的扫描将停止，本批模型列表可能失效。磁盘文件、历史记录和项目登记会保留。\n{}",
                    item.label.as_deref().unwrap_or("不可解密的目录记录")
                ),
                windows_sys::w!("移除扫描目录"),
            ) && visible(w)
            {
                saved::forget(&d.dir, id).map_err(|_| "未能保存移除操作，请重试")?;
                {
                    let mut j = d.job.lock().unwrap();
                    if j.model_lists.iter().any(|(root, _)| *root == id) {
                        j.model_lists.clear();
                        if let Some(grant) = &j.grant {
                            grant.revoke()
                        }
                        j.sequence += 1;
                    }
                    if j.patrol.rule(Some(id)).is_some() {
                        j.patrol.remove(id);
                        j.sequence += 1;
                    }
                    if (j.saved_root == Some(id) || j.pending_roots.contains(&id))
                        && let Some(grant) = &j.grant
                    {
                        grant.revoke();
                        j.sequence += 1;
                    }
                }
            }
        }
    }
    if !visible(w) {
        return Err("窗口已隐藏".into());
    }
    list()
}

#[tauri::command]
pub async fn scan_choice(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    id: [u8; 16],
    additional: Option<Vec<[u8; 16]>>,
    minimum: Option<u64>,
    hash: bool,
    reconcile: bool,
) -> Result<bool, String> {
    let d = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mut ids = vec![id];
        ids.extend(additional.unwrap_or_default());
        start(
            d,
            &window,
            &ids,
            minimum.unwrap_or_default(),
            hash,
            reconcile,
        )
    })
    .await
    .map_err(|_| "扫描准备中断")?
}
fn start(
    d: Arc<Desktop>,
    w: &tauri::WebviewWindow,
    ids: &[[u8; 16]],
    minimum: u64,
    hash: bool,
    reconcile: bool,
) -> Result<bool, String> {
    let _guard = d
        .candidates
        .try_lock()
        .map_err(|_| "请先完成当前本机确认")?;
    if !visible(w) || reconcile && !hash {
        return Err("扫描设置不可用".into());
    }
    let image = worker_image().map_err(|_| "文件组件未验证")?;
    let mut names = Vec::new();
    let grant = checked_saved(&d, ids, hash, &mut names)?;
    let combined = Grant::combine(grant, minimum).map_err(|_| "目录不可合并")?;
    if !confirm_scan(w, &names, hash, reconcile)? {
        return Ok(false);
    }
    begin_combined(&d, image, combined.quick().map_err(|_|"仅支持元数据扫描")?, reconcile, ids.to_vec())
}
fn unavailable(paths: &[String]) -> String {
    format!("unavailable:{}", serde_json::to_string(paths).unwrap_or_default())
}

fn checked_saved(d: &Desktop, ids: &[[u8; 16]], hash: bool, names: &mut Vec<String>) -> Result<Vec<Grant>,String> {
    // Collect the exact labels for a single native prompt. No worker starts
    // until every saved identity and the combined scope have been verified.
    saved::batch(&d.dir, ids, hash, |name| {
        names.push(name.to_owned());
        true
    }).map_err(|_| {
        let failed: Vec<_> = names.iter().zip(ids).filter(|(_,id)| {
            saved::authorize(&d.dir, **id, hash, |_| true).is_err()
        }).map(|(name,_)| name.clone()).collect();
        if failed.is_empty() { "目录重叠或选择已变化，请刷新常用目录后重试。".into() }
        else { unavailable(&failed) }
    })
}

fn confirm_scan(w: &tauri::WebviewWindow, names: &[String], hash: bool, reconcile: bool) -> Result<bool, String> {
    let detail = match (hash, reconcile) {
        (false, _) => "本次只查看文件信息，不会修改文件或保存新目录。",
        (true, false) => "读取文件内容查重，不会修改文件。",
        (true, true) => "读取文件内容查重并增量复核一次，不会修改文件。",
    };
    if !visible(w) { return Err("请回到主窗口后重试。".into()); }
    let approved = folder_confirm::confirm(w, names, false, detail)?;
    if !visible(w) { return Err("窗口已隐藏，未启动扫描。".into()); }
    Ok(approved)
}

// The candidates mutex excludes removal until every saved root is tracked.
fn begin_combined(
    d: &Arc<Desktop>,
    image: Image,
    grant: Grant,
    reconcile: bool,
    ids: Vec<[u8; 16]>,
) -> Result<bool, String> {
    let started = begin_selected(
        d.clone(),
        image,
        grant,
        reconcile,
        ids.first().copied(),
        vec![],
    )?;
    let mut j = d.job.lock().unwrap();
    if started && j.grant.is_some() {
        j.pending_roots = ids.into_iter().skip(1).collect();
    }
    Ok(started)
}
#[tauri::command]
pub async fn batch_models(
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
    batch: u64,
    id: [u8; 16],
    offset: u32,
) -> Result<Vec<saved::ModelRow>, String> {
    let d = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let current = || {
            if !visible(&window) {
                return None;
            }
            let job = d.job.lock().ok()?;
            if job.quitting
                || job.paused
                || job.scan_job.id != batch
                || job.grant.is_some()
                || job.model_lists.len() < 2
            {
                return None;
            }
            job.model_lists
                .iter()
                .find(|(root, _)| *root == id)
                .map(|(_, list)| list.clone())
        };
        let page = current()
            .ok_or("目录不在当前批次中")?
            .page(&d.dir, offset)
            .map_err(|_| "批次结果已失效")?;
        current().ok_or("批次已更新")?;
        Ok(page)
    })
    .await
    .map_err(|_| "读取中断")?
}

#[derive(Default)]
pub(super) struct DetailIndex{
    pub git:std::sync::Mutex<Option<(i64,usize,Vec<serde_json::Value>)>>,
    pub agents:std::sync::Mutex<Vec<serde_json::Value>>,
}
pub(super) type Index = std::sync::Mutex<Option<(i64, Arc<wumode_core::discovery::Catalog>)>>;
#[tauri::command]
pub async fn discover(
    state: State<'_, Arc<Desktop>>,
    index: State<'_, Arc<Index>>,
    window: tauri::WebviewWindow,
    id: i64,
) -> Result<Arc<wumode_core::discovery::Catalog>, String> {
    if !visible(&window) {
        return Err("窗口不可用".into());
    }
    let dir = state.dir.clone();
    let cache = index.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mut entry = cache.lock().map_err(|_| "分类不可用")?;
        if let Some((key, value)) = entry.as_ref()
            && *key == id
        {
            return Ok(value.clone());
        }
        let mut catalog = wumode_core::discovery::catalog(&dir, id).map_err(|_| "扫描明细不可用，请重新盘点")?;
        wumode_core::skill_roots::append(&dir, &mut catalog);
        let value = Arc::new(catalog);
        if !visible(&window) {
            return Err("窗口已隐藏".to_string());
        }
        *entry = Some((id, value.clone()));
        Ok(value)
    })
    .await
    .map_err(|_| "分类中断")?
}
#[tauri::command]
pub async fn agent_usage(
    details: State<'_,Arc<DetailIndex>>,
    state: State<'_, Arc<Desktop>>,
    window: tauri::WebviewWindow,
) -> Result<Option<serde_json::Value>, ()> {
    let details=details.inner().clone();
    let d = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move||{
        let live=||cleanup::check(&window,&d);
        if !live()||!cleanup::confirm_action(&window,"仅本次统计用户主目录内已知 AI 工具的会话、技能、插件、工作树、日志、缓存和 MCP 配置文件数量与大小？只查看目录项，不读取正文或凭据，不保存明细。",windows_sys::w!("AI 工具目录 · 只读")) || !live(){return Ok(None)}
        let usage=wumode_core::agent_usage(&d.dir,live).map_err(|_|())?;
        if !live(){return Err(())}
        let data=serde_json::json!(usage);
        *details.agents.lock().map_err(|_|())?=data.as_array().ok_or(())?.clone();
        Ok(Some(data))
    }).await.map_err(|_|())?
}
#[tauri::command]
pub async fn group_detail(
    details: State<'_,Arc<DetailIndex>>,
    state: State<'_, Arc<Desktop>>,
    index: State<'_, Arc<Index>>,
    window: tauri::WebviewWindow,
    id: i64,
    position: usize,
    offset: u32,
    git: bool,
) -> Result<serde_json::Value, String> {
    let details=details.inner().clone();
    let d = state.inner().clone();
    let cache = index.inner().clone();
    tauri::async_runtime::spawn_blocking(move||{
        if !visible(&window){return Err("窗口不可用".to_owned())}
        let catalog=cache.lock().map_err(|_|"分类不可用")?.as_ref().filter(|(key,_)|*key==id).ok_or("请重新读取目录")?.1.clone();
        let group=catalog.groups.get(position).ok_or("已失效")?;
        let value=if git{
            if group.marker!="Git 仓库" || !cleanup::check(&window,&d){return Err("仓库不可用".into())}
            if !cleanup::confirm_action(&window,&format!("只读查看该仓库的本地分支与工作树登记？不运行 Git，不读取工作区内容，不联网。\n{}",group.path),windows_sys::w!("查看 Git 登记")){return Err("已取消".into())}
            let rows=wumode_core::review::registrations(std::path::Path::new(&group.path)).map_err(|_|"无法读取本地 Git 登记")?;
            let summaries=rows.iter().map(|(path,branch,locked)|serde_json::json!({
                "Git 工作树":std::path::Path::new(path).file_name().and_then(|v|v.to_str()),
                "分支":branch,"锁定":locked
            })).collect();
            *details.git.lock().map_err(|_|"登记不可用")?=Some((id,position,summaries));
            serde_json::json!(rows)
        }else{
            let rows=wumode_core::discovery::contents(&d.dir,id,group,offset).map_err(|_|"明细不可用，请核对扫描范围")?;
            serde_json::json!(rows)
        };
        if !visible(&window){return Err("窗口不可用".to_owned())}
        Ok(value)
    }).await.map_err(|_|"读取中断")?
}
#[tauri::command]
pub async fn use_groups(
    state: State<'_, Arc<Desktop>>,
    index: State<'_, Arc<Index>>,
    window: tauri::WebviewWindow,
    id: i64,
    indices: Vec<usize>,
    save: bool,
) -> Result<(), String> {
    let d = state.inner().clone();
    let cache = index.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        if !visible(&window)
            || indices.is_empty()
            || indices.len() > saved::MAX_CHOICES
            || (!save && indices.len() != 1)
        {
            return Err("选择无效".to_string());
        }
        let _guard = d
            .candidates
            .try_lock()
            .map_err(|_| "请先完成当前本机确认")?;
        let snapshot = cache
            .lock()
            .map_err(|_| "分类不可用")?
            .as_ref()
            .filter(|(key, _)| *key == id)
            .ok_or("请重新读取扫描结果")?
            .1
            .clone();
        let paths = indices
            .iter()
            .map(|&i| {
                snapshot
                    .groups
                    .get(i)
                    .map(|g| g.path.clone())
                    .ok_or("目录已失效")
            })
            .collect::<Result<Vec<_>, _>>()?;
        let data =
            serde_json::to_vec(&FolderBackup { version: 1, paths }).map_err(|_| "路径无效")?;
        let labels = parse_backup(&data)?;
        if !visible(&window) {return Err("窗口已隐藏".into())}
        if save {
            let failed: Vec<_> = labels.iter().filter(|name|
                wumode_core::skill_roots::grant(&d.dir,std::path::Path::new(name),false).is_err()
            ).cloned().collect();
            if !failed.is_empty() {return Err(unavailable(&failed))}
            if !folder_confirm::confirm(&window, &labels, true, "只保存目录位置，不会开始扫描或开启自动巡检。")? {
                return Err("已取消保存".into());
            }
            if !visible(&window) {return Err("窗口已隐藏，未保存目录。".into())}
        }
        let paths = labels
            .into_iter()
            .map(std::path::PathBuf::from)
            .collect::<Vec<_>>();
        if save {
            let categories: Vec<_> = indices.iter().map(|&i| match snapshot.groups[i].kind {
                "projects" => "开发项目",
                "models" => "模型与绘画",
                "agents" | "skills" | "plugins" | "mcp" => "AI 工具目录",
                "cache" => "开发工具",
                _ => "",
            }).collect();
            saved::remember_typed(&d.dir, &paths, &categories)
                .map_err(|_| "未保存。请检查目录可用性、受保护范围和 512 项上限")?;
        } else {
            let _grant = Grant::local(&paths[0], std::slice::from_ref(&d.dir), false)
                .map_err(|_| "目录已变化、受保护或不可访问")?;
            wumode_core::discovery::open_local_folder(&paths[0],crate::vault::open_directory)
                .map_err(|_| "无法定位目录")?;
        }
        Ok(())
    })
    .await
    .map_err(|_| "操作中断")?
}

#[tauri::command]
pub async fn scan_suggestions(
    state: State<'_, Arc<Desktop>>,
    index: State<'_, Arc<Index>>,
    window: tauri::WebviewWindow,
    id: i64,
    indices: Vec<usize>,
    ids: Vec<[u8; 16]>,
    minimum: u64,
    hash: bool,
    reconcile: bool,
    problem: Option<usize>,
) -> Result<bool, String> {
    let d = state.inner().clone();
    let cache = index.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = d.candidates.try_lock().map_err(|_| "请先完成当前确认")?;
        if !visible(&window) || indices.len() + ids.len() > saved::MAX_CHOICES || reconcile && !hash {
            return Err("请核对范围，最多选择 512 个位置".into());
        }
        let catalog = cache
            .lock()
            .map_err(|_| "分类不可用")?
            .as_ref()
            .filter(|(key, _)| *key == id)
            .ok_or("请重新读取扫描结果")?
            .1
            .clone();
        let mut names = vec![];
        let mut roots = if ids.is_empty() {
            vec![]
        } else {
            checked_saved(&d, &ids, hash, &mut names)?
        };
        let mut paths = vec![];
        if let Some(i) = problem {
            let p = PathBuf::from(&catalog.problems.get(i).ok_or("位置已失效")?.0);
            let path = if p.is_dir() {
                p
            } else {
                p.parent().ok_or("目录不可用")?.to_owned()
            };
            paths.push(path)
        } else {
            for i in indices {
                paths.push(PathBuf::from(
                    &catalog.groups.get(i).ok_or("目录已失效")?.path,
                ))
            }
        }
        let mut failed = Vec::new();
        for p in paths {
            match wumode_core::skill_roots::grant(&d.dir,&p,hash) {
                Ok(grant) => roots.push(grant),
                Err(_) => failed.push(p.display().to_string()),
            }
            names.push(p.display().to_string());
        }
        if !failed.is_empty() {
            return Err(if problem.is_some() { "该位置不可访问或受保护，请检查后再试。".into() } else { unavailable(&failed) });
        }
        let grant = Grant::combine(roots, minimum).and_then(Grant::quick).map_err(|_| "所选目录重叠或不可用")?;
        if !confirm_scan(&window, &names, hash, reconcile)? {
            return Ok(false);
        }
        begin_combined(
            &d,
            worker_image().map_err(|_| "文件组件未验证")?,
            grant,
            reconcile,
            ids,
        )
    })
    .await
    .map_err(|_| "扫描准备中断")?
}
