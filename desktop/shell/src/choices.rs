use super::*;
use witchup_core::saved::{self, Choice};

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
        if !visible(&window)||reconcile&&!hash{return Err("扫描设置不可用".into())}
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
        if let Some(kind)=collection{
          if !selection.is_empty() || !matches!(kind.as_str(),"models"|"flows") || (kind=="flows" && hash){return Err("目录类型无效".into())}
          roots=roots.into_iter().map(|g|g.collection(kind=="models")).collect();
        }
        let grant=Grant::combine(roots,minimum).map_err(|_|"请核对扫描范围，已选整盘时无需重复选择盘内目录")?;
        let grant=if quick.unwrap_or(false){grant.quick().map_err(|_|"快速盘点不能同时查重")?}else{grant};
        let names=grant.ranges().join("\n");
        if !visible(&window)||!cleanup::confirm_action(&window,&format!("合并扫描以下位置？\n{names}\n{mode}。查重下限 {minimum} MiB。跳过受保护位置和链接，不会修改文件。"),windows_sys::w!("确认磁盘扫描"))||!visible(&window){return Ok(false)}
        let grant = if mft.unwrap_or(false) {
            if selection.len()!=1 || !quick.unwrap_or(false) || grant.ranges().len()!=1 || !visible(&window){return Err("MFT 仅限单个本地磁盘的快速盘点".into())}
            if let (Some(pin),Some(cert))=(MFT_PIN,WORKER_CERT)
                && cleanup::confirm_action(&window,&format!("本次允许读取 {} 盘无文件名的 USN 变更记录并复用本地索引吗？无法复用时，独立组件可请求管理员权限读取整卷 NTFS 文件名、编号、属性与大小，包括私密及无访问权目录的元数据。仅在本地保存普通权限允许的盘点结果和编号。拒绝或失败则使用普通快速盘点。",selection[0].0),windows_sys::w!("可选的 MFT 盘点")) {
                grant.allow_mft(pin,cert).map_err(|_|"MFT 范围无效")?
            } else {grant}
        } else if quick.unwrap_or(false) && grant.ranges().len() == 1 && visible(&window)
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
    Add,
    Remove { id: [u8; 16] },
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
        Action::Add => {
            let Some(path) = rfd::FileDialog::new()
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
                    .map_err(|_| "保存失败。请检查目录身份、保护范围和 32 项上限。")?;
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
                    "移除此目录选择，并停止由它发起的扫描？不会删除文件或历史记录。\n{}",
                    item.label.as_deref().unwrap_or("不可解密的目录记录")
                ),
                windows_sys::w!("移除扫描目录"),
            ) && visible(w)
            {
                {
                    let mut j = d.job.lock().unwrap();
                    if j.model_lists.iter().any(|(root, _)| *root == id) {
                        j.model_lists.clear();
                        if let Some(grant) = &j.grant {
                            grant.revoke()
                        }
                        j.sequence += 1;
                    }
                    if j.patrol.root == Some(id) {
                        j.patrol = Default::default();
                    }
                    if (j.saved_root == Some(id) || j.pending_roots.contains(&id))
                        && let Some(grant) = &j.grant
                    {
                        grant.revoke();
                        j.sequence += 1;
                    }
                }
                saved::forget(&d.dir, id).map_err(|_| "未能保存移除操作，请重试")?;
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
    let detail = match (hash, reconcile) {
        (false, _) => "仅盘点元数据",
        (true, false) => "读取文件内容查重",
        (true, true) => "读取文件内容查重并增量复核一次",
    };
    let mut declined = false;
    let mut index = 0;
    let grant = saved::batch(&d.dir, ids, hash, |name| {
        index += 1;
        declined = !visible(w)
            || !cleanup::confirm_action(
                w,
                &format!(
                    "仅本次允许扫描以下目录？（{index}/{}）\n{name}\n{detail}\n全部确认后合并为一次盘点。",
                    ids.len()
                ),
                windows_sys::w!("确认扫描范围"),
            )
            || !visible(w);
        !declined
    });
    if declined {
        return Ok(false);
    }
    let grant = grant.map_err(|_| "目录重叠、已离线、被替换或选择已失效，请重新核对")?;
    if !visible(w) {
        return Ok(false);
    }
    let combined = Grant::combine(grant, minimum).map_err(|_| "目录不可合并")?;
    begin_combined(&d, image, combined, reconcile, ids.to_vec())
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
