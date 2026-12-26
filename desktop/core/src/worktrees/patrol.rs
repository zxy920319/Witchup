//! Opt-in per-repository patrol. Only Git removes a checkout.
#[path = "journal.rs"]
mod journal;
#[path = "review.rs"]
pub mod review;
use super::*;
use crate::{coordinator::local_data, reports::plan::Id, store::control};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    time::{Duration, SystemTime},
};
use windows_sys::Win32::Storage::FileSystem::*;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Policy {
    pub root: Id,
    pub repo: PathBuf,
    pub target: String,
    key: [u32; 3],
}
fn file(path: &Path, exclusive: bool) -> R<File> {
    let mut opts = File::options();
    opts.access_mode(FILE_READ_ATTRIBUTES | if exclusive { DELETE } else { 0 })
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT);
    if exclusive {
        opts.share_mode(0);
    }
    let f = opts.open(path).map_err(|_| "占用中或权限不足")?;
    if f.metadata().map_err(|_| "无法读取属性")?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT
        != 0
    {
        return Err("含链接或挂载点".into());
    }
    Ok(f)
}
fn key(p: &Path) -> R<[u32; 3]> {
    identity(&file(p, false)?)
}
fn identity(f: &File) -> R<[u32; 3]> {
    let mut i = BY_HANDLE_FILE_INFORMATION::default();
    if unsafe { GetFileInformationByHandle(f.as_raw_handle(), &mut i) } == 0 {
        return Err("身份未知".into());
    }
    Ok([i.dwVolumeSerialNumber, i.nFileIndexHigh, i.nFileIndexLow])
}

// Inspect the original spelling before resolving it. Canonicalizing first
// would hide a junction to another checkout or to the main repository.
fn checked_dir(path: &Path) -> R<PathBuf> {
    let _pins = crate::scan::local_directory(path).map_err(|_| "目录含链接、挂载点或不可访问")?;
    real(path)
}

fn unique_id(f: &File) -> R<[u32; 3]> {
    if !f.metadata().map_err(|_| "无法读取文件身份")?.is_dir()
        && crate::scan::links(f).map_err(|_| "无法核实链接数")? != 1
    {
        return Err("共享硬链接，已保留".into());
    }
    identity(f)
}

fn target(repo: &Path) -> R<String> {
    let settings = git(
        repo,
        &["config", "--local", "--no-includes", "--null", "--list"],
    )?;
    let mut flow = None;
    let mut remote = false;
    for entry in settings.split_terminator('\0') {
        let (key, value) = entry.split_once('\n').unwrap_or((entry, ""));
        let key = key.to_ascii_lowercase();
        if [
            "include.",
            "includeif.",
            "filter.",
            "extensions.",
            "core.worktree",
            "core.sparsecheckout",
        ]
        .iter()
        .any(|k| key.starts_with(k))
        {
            return Err("仓库配置需要人工检查".into());
        }
        if key == "gitflow.branch.develop" && flow.replace(value).is_some() {
            return Err("开发分支配置冲突".into());
        }
        remote |= key.starts_with("remote.") && key.ends_with(".url");
    }
    if let Some(name) = flow {
        return Ok(name.to_owned());
    }
    let refs = git(
        repo,
        &[
            "for-each-ref",
            "--format=%(refname)%09%(symref)",
            "refs/heads",
            "refs/remotes",
        ],
    )?;
    let mut defaults = std::collections::BTreeSet::new();
    let mut local = Vec::new();
    for line in refs.lines() {
        let (name, sym) = line.split_once('\t').ok_or("分支信息不完整")?;
        if let Some(name) = name.strip_prefix("refs/heads/") {
            if matches!(name, "main" | "master" | "develop") {
                local.push(name);
            }
        } else if let Some(prefix) = name.strip_suffix("/HEAD") {
            let base = sym
                .strip_prefix(prefix)
                .and_then(|v| v.strip_prefix('/'))
                .ok_or("远端默认分支无效")?;
            defaults.insert(base);
        }
    }
    if defaults.len() == 1 {
        return Ok(defaults.into_iter().next().unwrap().into());
    }
    // A checkout need not be on main. A uniquely tracked integration branch
    // provides a local target even when clone/fetch never created origin/HEAD.
    // Remote deletion gates still require live default and delivery evidence.
    if defaults.is_empty() && remote && local.len() == 1 {
        let name = local[0];
        let reference = format!("refs/heads/{name}");
        let upstream = git(repo, &["for-each-ref", "--format=%(upstream)", &reference])?;
        if upstream == format!("refs/remotes/origin/{name}")
            && git(repo, &["show-ref", "--verify", "--quiet", &upstream]).is_ok()
        {
            return Ok(name.to_owned());
        }
    }
    if defaults.is_empty() && !remote && local.len() == 1 {
        let head = git(repo, &["symbolic-ref", "HEAD"])?;
        if head == format!("refs/heads/{}", local[0]) {
            return Ok(local[0].into());
        }
    }
    Err("无法唯一确定集成分支，保留".into())
}

pub fn discover(scope: &Path, live: impl Fn() -> bool) -> R<(Vec<PathBuf>, usize)> {
    let mut pending = vec![real(scope)?];
    let mut repos = Vec::new();
    let mut skipped = 0;
    while let Some(dir) = pending.pop() {
        if !live() {
            return Err("已暂停".into());
        }
        let Ok(m) = fs::symlink_metadata(&dir) else {
            skipped += 1;
            continue;
        };
        if m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            continue;
        }
        match fs::symlink_metadata(dir.join(".git")) {
            Ok(m) if m.is_dir() && m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0 => {
                repos.push(dir.clone())
            }
            Ok(_) => continue,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(_) => {
                skipped += 1;
                continue;
            }
        }
        let Ok(entries) = fs::read_dir(&dir) else {
            skipped += 1;
            continue;
        };
        for item in entries {
            let Ok(item) = item else {
                skipped += 1;
                continue;
            };
            if !item.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            if matches!(
                item.file_name()
                    .to_string_lossy()
                    .to_ascii_lowercase()
                    .as_str(),
                ".git"
                    | ".wumode"
                    | ".witchup"
                    | "node_modules"
                    | "target"
                    | ".venv"
                    | ".cache"
                    | "$recycle.bin"
                    | "system volume information"
            ) {
                continue;
            }
            pending.push(item.path());
        }
    }
    repos.sort();
    Ok((repos, skipped))
}

impl Policy {
    pub fn detect(root: Id, folder: &Path, repo: &Path) -> R<Self> {
        Self::register(root, folder, repo, target(repo)?).map_err(|_| "集成分支在本地不可用".into())
    }
    pub fn register(root: Id, folder: &Path, repo: &Path, target: String) -> R<Self> {
        let repo = checked_dir(repo)?;
        if !repo.starts_with(checked_dir(folder)?)
            || !repo.join(".git").is_dir()
            || target.is_empty()
            || target.len() > 220
        {
            return Err("请选择巡检范围内的主仓库和集成分支".into());
        }
        let key = key(&repo.join(".git"))?;
        git(
            &repo,
            &["check-ref-format", &format!("refs/heads/{target}")],
        )?;
        git(
            &repo,
            &["rev-parse", "--verify", &format!("refs/heads/{target}")],
        )
        .map_err(|_| "本地找不到该集成分支")?;
        Ok(Self {
            root,
            repo,
            target,
            key,
        })
    }
    fn validate(&self, folder: &Path) -> R<()> {
        if Self::register(self.root, folder, &self.repo, self.target.clone())? != *self {
            return Err("仓库已替换，请重新授权".into());
        }
        Ok(())
    }
}
fn recent(p: &Path, grace: Duration) -> R<bool> {
    let m = fs::symlink_metadata(p).map_err(|_| "无法核对时间")?;
    Ok(SystemTime::now()
        .duration_since(m.modified().map_err(|_| "无法核对时间")?)
        .unwrap_or_default()
        < grace)
}
fn idle(root: &Path, grace: Duration, mut budget: usize) -> R<(u64, [u8; 32])> {
    let mut stamp = Sha256::new();
    let size = inspect_idle(root, root, grace, &mut budget, &mut stamp)?;
    Ok((size, stamp.finalize().into()))
}

fn inspect_idle(
    dir: &Path,
    root: &Path,
    grace: Duration,
    budget: &mut usize,
    stamp: &mut Sha256,
) -> R<u64> {
    // An exclusive directory handle also blocks our own read_dir on Windows.
    for n in unique_id(&file(dir, true)?)? {
        stamp.update(n.to_le_bytes());
    }
    if recent(dir, grace)? {
        return Err("近期仍有活动".into());
    }
    let mut total = 0;
    for entry in fs::read_dir(dir).map_err(|_| "目录不可读")? {
        *budget = budget.checked_sub(1).ok_or("目录过大，需手动检查")?;
        let p = entry.map_err(|_| "目录不可读")?.path();
        let m = fs::symlink_metadata(&p).map_err(|_| "文件已变化")?;
        if m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err("含链接或挂载点".into());
        }
        if p.file_name().unwrap().eq_ignore_ascii_case(".git") && (dir != root || m.is_dir()) {
            return Err("含嵌套仓库".into());
        }
        stamp.update(p.to_str().ok_or("路径不可读")?.as_bytes());
        stamp.update(m.last_write_time().to_le_bytes());
        stamp.update(m.len().to_le_bytes());
        if m.is_dir() {
            total += inspect_idle(&p, root, grace, budget, stamp)?
        } else {
            for n in unique_id(&file(&p, true)?)? {
                stamp.update(n.to_le_bytes());
            }
            if recent(&p, grace)? {
                return Err("近期仍有活动".into());
            }
            total += m.len();
        }
    }
    Ok(total)
}

const DOCKER_UNKNOWN: &str = "Docker 挂载状态未知";
fn resources(state: &Path, dir: &Path, live: &impl Fn() -> bool) -> R<()> {
    if !live() {
        return Err("已暂停".into());
    }
    let pins = crate::scan::local_directory(dir).map_err(|_| "目录身份未知")?;
    crate::coordinator::Ledger::require_idle(state, &pins)
        .map_err(|_| "AI 任务仍在使用工作树或状态未知")?;
    if let Some(reason) =
        crate::processes::checkout_busy(dir).map_err(|_| "本机进程或端口状态未知")?
    {
        return Err(reason);
    }
    if crate::tools::docker::checkout_mounted(dir, live).map_err(|_| DOCKER_UNKNOWN)? {
        return Err("Docker 容器仍在挂载工作树".into());
    }
    Ok(())
}

fn removals(state: &Path) -> crate::Result<rusqlite::Connection> {
    let db = control(state)?;
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS tree_removals(id INTEGER PRIMARY KEY,body BLOB NOT NULL)",
    )?;
    Ok(db)
}
// Patrol and user cleanup run synchronously under the desktop candidate lock.
thread_local! { static TASK: std::cell::RefCell<Option<(String,bool)>> = const {std::cell::RefCell::new(None)}; }
pub fn cleanup_task<T>(manual: bool, f: impl FnOnce() -> T) -> T {
    struct Restore(Option<(String, bool)>);
    impl Drop for Restore {
        fn drop(&mut self) {
            TASK.replace(self.0.take());
        }
    }
    let id = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos()
        .to_string();
    let _guard = Restore(TASK.replace(Some((id, manual))));
    journal::batch(f)
}
fn manual_task() -> bool {
    TASK.with_borrow(|t| t.as_ref().is_some_and(|(_, manual)| *manual))
}
fn tag(entry: &mut Value) {
    TASK.with_borrow(|t| {
        if let Some((id, manual)) = t {
            entry["task"] = json!(id);
            entry["manual"] = json!(manual);
        }
    });
}
pub fn selection_error(state: &Path, path: &str, reason: &str) -> crate::Result<bool> {
    if journal::record_failure(state, Path::new(path), reason)? {
        return Ok(true);
    }
    skipped(state, path, reason)?;
    Ok(false)
}
pub fn skipped(state: &Path, path: &str, reason: &str) -> crate::Result<()> {
    let mut entry = json!({"path":path,"skipped":true,"reason":reason,"time":SystemTime::now().duration_since(SystemTime::UNIX_EPOCH)?.as_secs(),"bytes":0});
    tag(&mut entry);
    let sealed = local_data(SECRET, &serde_json::to_vec(&entry)?, true)?;
    removals(state)?.execute("INSERT INTO tree_removals(body) VALUES(?)", [sealed])?;
    Ok(())
}
pub fn history(state: &Path) -> crate::Result<Vec<Value>> {
    Ok(activity(state)?
        .into_iter()
        .filter(|v| v["skipped"] != true)
        .take(500)
        .collect())
}
pub fn activity(state: &Path) -> crate::Result<Vec<Value>> {
    let db = removals(state)?;
    let mut stmt = db.prepare("SELECT body FROM tree_removals ORDER BY id DESC")?;
    let mut out = Vec::new();
    for bytes in stmt.query_map([], |r| r.get::<_, Vec<u8>>(0))? {
        let mut row = serde_json::from_slice(&local_data(SECRET, &bytes?, false)?)?;
        journal::reconcile(&mut row);
        out.push(row);
    }
    Ok(out)
}

// Removing a checkout and deleting a ref have different proof requirements.
// A named creation base plus a matching merge on that same branch is
// independent evidence. Never pick an arbitrary ref containing HEAD.
pub(super) fn creation_target(repo: &Path, branch: &str) -> Option<String> {
    let log = git(repo, &["reflog", "show", "-128", "--format=%gs", branch]).ok()?;
    let raw = log.lines().last()?.strip_prefix("branch: Created from ")?;
    let name = raw.strip_prefix("refs/heads/").unwrap_or(raw);
    if matches!(name, "HEAD" | "main" | "master" | "develop" | "trunk") || name.starts_with('-') {
        return None;
    }
    let reference = format!("refs/heads/{name}");
    git(repo, &["check-ref-format", &reference]).ok()?;
    git(repo, &["show-ref", "--verify", "--quiet", &reference]).ok()?;
    Some(name.to_string())
}
fn valid_target(p: &Policy, branch: &str) -> R<bool> {
    Ok(
        target(&p.repo)? == p.target
            || creation_target(&p.repo, branch).as_ref() == Some(&p.target),
    )
}
// Never discard unique commits, even if a squash produced identical files.
fn remove_local_branch(
    p: &Policy,
    branch: &str,
    head: &str,
    tip: &str,
    live: &impl Fn() -> bool,
    fence: &journal::Fence,
    state: &Path,
) -> R<()> {
    let name = branch.strip_prefix("refs/heads/").ok_or("不是本地分支")?;
    let target_ref = format!("refs/heads/{}", p.target);
    if name == p.target
        || matches!(
            name.to_ascii_lowercase().as_str(),
            "head" | "main" | "master" | "develop" | "trunk"
        )
    {
        return Err("受保护的主线分支".into());
    }
    let repo = &p.repo;
    if !valid_target(p, branch)? || git(repo, &["rev-parse", "--verify", &target_ref])? != tip {
        return Err("集成分支已变化".into());
    }
    git(repo, &["merge-base", "--is-ancestor", head, tip])
        .map_err(|_| "原提交未进入本地集成分支")?;
    if git(repo, &["worktree", "list", "--porcelain", "-z"])?
        .split("\0\0")
        .any(|r| field(r, "branch ") == Some(branch))
    {
        return Err("分支已被其他工作树使用".into());
    }
    let refs = git(
        repo,
        &[
            "for-each-ref",
            "--format=%(refname)%09%(objectname)%09%(symref)",
            branch,
        ],
    )?;
    if refs != format!("{branch}\t{head}\t") || !live() {
        return Err("分支已变化或巡检暂停".into());
    }
    fence.verify(state)?;
    // Git performs its own checked-out, upstream and merge checks and removes
    // the local branch configuration. Do not retry with force or a remote flag.
    git(repo, &["branch", "--delete", "--", name]).map_err(|_| "Git 安全检查未通过")?;
    Ok(())
}

fn available(dir: &Path) -> Option<i64> {
    use std::os::windows::ffi::OsStrExt;
    let wide = dir.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
    let mut free = 0;
    (unsafe {
        GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut free,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    } != 0)
        .then_some(free as i64)
}
fn candidate(
    pin: Option<[u8; 32]>,
    state: &Path,
    p: &Policy,
    scope: &Path,
    repo_scope: &Path,
    keep_branch: bool,
    prior: &Value,
    scan: &Value,
    row: &Value,
    grace: Duration,
    execute: bool,
    live: &impl Fn() -> bool,
) -> R<(u64, String)> {
    let raw = row["path"].as_str().ok_or("目录未知")?;
    let dir = checked_dir(Path::new(raw))?;
    if !dir.starts_with(checked_dir(scope)?)
        || p.repo.starts_with(&dir)
        || dir.starts_with(p.repo.join(".git"))
    {
        return Err("越界".into());
    }
    let admin = PathBuf::from(row["identity"][1].as_str().ok_or("登记未知")?);
    if admin.parent() != Some(p.repo.join(".git/worktrees").as_path()) {
        return Err("登记不匹配".into());
    }
    review::guard(state, &dir)?;
    let id = key(&dir)?;
    for f in ["HEAD", "logs/HEAD", "index"] {
        let path = admin.join(f);
        if path.try_exists().map_err(|_| "活动未知")? && recent(&path, grace)? {
            return Err("近期仍有 Git 活动".into());
        }
    }
    let (size, stamp) = idle(&dir, grace, 200000)?;
    checked_dir(&admin)?;
    let admin_stamp = idle(&admin, Duration::ZERO, 4096)?;
    if !live() {
        return Err("已暂停".into());
    }
    resources(state, &dir, live)?;
    let local = row["reason"] == "git-candidate";
    let authority = if local {
        String::new()
    } else {
        delivery::check(p, &dir, scan, row, pin, live)?
    };
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_err(|_| "时间异常")?
        .as_secs();
    let at = if let Some(at) = row["landing"].as_u64() {
        at
    } else if matches!(
        row["proof"].as_str(),
        Some("squashed-delta" | "replayed-commits")
    ) {
        let target = format!("refs/heads/{}", p.target);
        let date = git(
            &p.repo,
            &[
                "reflog",
                "show",
                "-1",
                "--date=unix",
                "--format=%gD",
                &target,
            ],
        )?;
        date.rsplit_once("@{")
            .and_then(|(_, v)| v.trim_end_matches('}').parse().ok())
            .ok_or("合并时间未知")?
    } else {
        use sha2::{Digest, Sha256};
        let c = control(state).map_err(|_| "记录不可用")?;
        c.execute_batch(
            "CREATE TABLE IF NOT EXISTS workspace_landing(k BLOB PRIMARY KEY,t INTEGER NOT NULL)",
        )
        .map_err(|_| "时间记录不可用")?;
        let id = Sha256::digest(
            json!([id, row["head"], row["identity"], row["proof"], authority]).to_string(),
        )
        .to_vec();
        c.execute(
            "INSERT OR IGNORE INTO workspace_landing VALUES(?,?)",
            rusqlite::params![id, now],
        )
        .map_err(|_| "记录失败")?;
        c.query_row("SELECT t FROM workspace_landing WHERE k=?", [id], |r| {
            r.get::<_, u64>(0)
        })
        .map_err(|_| "时间未知")?
    };
    if now.saturating_sub(at) < 86400 {
        return Err("合并确认未满 24 小时".into());
    }
    if row["ignored"].as_u64().unwrap_or(0) > 0 {
        let end = SystemTime::UNIX_EPOCH + Duration::from_secs(at + 1);
        let local_files = git(&dir, &["ls-files", "--others", "-z"])?;
        for raw in local_files.split_terminator('\0') {
            let rel = Path::new(raw);
            if let Some(kind) = review::workspace::storage::review_kind(rel) {
                return Err(format!("忽略文件包含{kind}，需单独审查"));
            }
            if row["outputs"].as_array().is_some_and(|a| {
                a.iter()
                    .any(|v| v.as_str().is_some_and(|s| rel.starts_with(s)))
            }) {
                continue;
            }
            let m = fs::symlink_metadata(dir.join(rel)).map_err(|_| "文件不可读")?;
            if m.modified().map_err(|_| "时间未知")? > end
                || m.created().map_err(|_| "时间未知")? > end
            {
                return Err("合并后仍有本地内容，需确认".into());
            }
        }
    }
    p.validate(repo_scope)?;
    if !valid_target(p, row["branch"].as_str().ok_or("分支未知")?)? {
        return Err("集成分支已变化".into());
    }
    if !local && delivery::check(p, &dir, scan, row, pin, live)? != authority {
        return Err("交付或远端已变化".into());
    }
    resources(state, &dir, live)?;
    let check = preview(&p.repo, &p.target, scope, prior.clone())?;
    if check["tip"] != scan["tip"]
        || !check["rows"].as_array().is_some_and(|a| a.contains(row))
        || key(&dir)? != id
    {
        return Err("复查时状态改变".into());
    }
    for f in ["HEAD", "logs/HEAD", "index"] {
        let path = admin.join(f);
        if path.try_exists().map_err(|_| "活动未知")? && recent(&path, grace)? {
            return Err("复查时仍有 Git 活动".into());
        }
    }
    if !execute {
        return Ok((size, "可回收".into()));
    }
    let branch = row["branch"].as_str().ok_or("分支未知")?;
    let head = row["head"].as_str().ok_or("提交未知")?;
    let tip = scan["tip"].as_str().ok_or("目标未知")?;
    let mut entry = json!({
        "target":p.target,"proof":row["proof"],"repo":p.repo.to_string_lossy().trim_start_matches(r"\\?\"),
        "branch":branch.trim_start_matches("refs/heads/"),"head":head,
        "path":raw,"bytes":size,"branchDeleted":false,"branchReason":"未执行分支删除",
        "time":SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_secs()
    });
    entry["admin"] = json!(admin);
    if idle(&dir, grace, 200000)? != (size, stamp)
        || key(&dir)? != id
        || checked_dir(Path::new(raw))? != dir
        || idle(&admin, Duration::ZERO, 4096)? != admin_stamp
        || !live()
    {
        return Err("目录变化或已暂停".into());
    }
    let _protection = review::MUTATION.lock().map_err(|_| "无法复核保护")?;
    review::guard(state, &dir)?;
    let fence = journal::Fence::begin(state, &p.repo, &dir, &mut entry)?;
    let before = available(&dir);
    if !live() || git(&p.repo, &["worktree", "remove", "--", raw]).is_err() {
        return Err("移除结果不明，保留记录，请核对目录及登记".into());
    }
    entry["freed"] = json!(
        before
            .zip(available(dir.parent().unwrap()))
            .map(|(a, b)| b - a)
    );
    if dir.try_exists().unwrap_or(true)
        || row["head"] != git(&p.repo, &["rev-parse", "--verify", branch])?
        || git(&p.repo, &["worktree", "list", "--porcelain", "-z"])?
            .split("\0\0")
            .any(|r| field(r, "worktree ") == Some(raw))
    {
        return Err("操作后核验未通过，请检查 Git".into());
    }
    if keep_branch {
        entry["branchReason"] = json!("按勾选清理，保留分支");
        fence.finish(state, entry)?;
        return Ok((size, "已保留本地分支".into()));
    }
    let outcome = match remove_local_branch(p, branch, head, tip, live, &fence, state) {
        Ok(()) => {
            entry["branchDeleted"] = json!(true);
            entry["branchReason"] = Value::Null;
            "已删除本地分支".to_owned()
        }
        Err(reason) => {
            entry["branchReason"] = json!(reason);
            format!("已保留本地分支 · {reason}")
        }
    };
    fence.finish(state, entry)?;
    Ok((size, outcome))
}
fn why(code: &str) -> &'static str {
    match code {
        "primary" => "主目录",
        "locked" => "已锁定",
        "detached" => "分离 HEAD",
        "not-integrated" => "尚未合入",
        "ignored-content" => "含忽略文件",
        "local-changes" => "本地有修改或未跟踪文件",
        "git-candidate" => "合并证据通过，等待巡检复核",
        "contained-no-work-proof" | "contained-no-merge-proof" => "缺少独立开发或合并记录",
        "content-equivalent-review" => "内容等价，需复核",
        "landed-paths-changed" => "合入后相关文件已变化",
        "outside-scope" => "不在授权目录内",
        "submodule" => "含子模块",
        "stale-registration" => "失效登记",
        "operation-active" => "Git 操作中",
        "integration-branch" => "集成分支",
        _ => "无法确认，保留",
    }
}
const SECRET: [u8; 32] = *b"WuMode:worktree:patrol:state:001";
pub fn run(
    state: &Path,
    p: &Policy,
    scope: &Path,
    execute: bool,
    live: impl Fn() -> bool,
) -> crate::Result<Vec<String>> {
    run_checked(state, p, scope, execute, None, live)
}
pub fn run_checked(
    state: &Path,
    p: &Policy,
    scope: &Path,
    execute: bool,
    pin: Option<[u8; 32]>,
    live: impl Fn() -> bool,
) -> crate::Result<Vec<String>> {
    run_scoped(state, p, scope, execute, pin, &[], false, live)
}
pub fn run_scoped(
    state: &Path,
    p: &Policy,
    scope: &Path,
    execute: bool,
    pin: Option<[u8; 32]>,
    roots: &[PathBuf],
    assess: bool,
    live: impl Fn() -> bool,
) -> crate::Result<Vec<String>> {
    journal::batch(|| run_inner(state, p, scope, execute, pin, roots, assess, live, None))
}

// A linked checkout on a second saved root has two independent grants.
// Keep the original root for the repository and restrict the second to
// this exact checkout. No cross-root candidate is ever executed by patrol.
fn external_candidate(
    state: &Path,
    p: &Policy,
    repo_scope: &Path,
    scope: &Path,
    raw: &str,
    selected: Option<&Value>,
    live: &impl Fn() -> bool,
) -> R<Value> {
    p.validate(repo_scope)?;
    let dir = checked_dir(Path::new(raw))?;
    let root = checked_dir(scope)?;
    if dir == root
        || !dir.starts_with(&root)
        || dir.starts_with(checked_dir(repo_scope)?)
        || p.repo.starts_with(&dir)
    {
        return Err("外部检出不在独立授权范围内".into());
    }
    let scan = preview(&p.repo, &p.target, &root, Value::Null)?;
    let row = scan["rows"]
        .as_array()
        .and_then(|a| a.iter().skip(1).find(|r| r["path"] == raw))
        .ok_or("登记已变化")?;
    if row["modified"].as_u64().unwrap_or_default() > 0 {
        return Err("有本地修改、暂存区变化或未跟踪文件".into());
    }
    if row["ignored"].as_u64().unwrap_or_default() > 0 {
        return Err("含忽略文件，需单独审查".into());
    }
    if row["reason"] != "git-candidate" || row["modified"] != 0 || row["ignored"] != 0 {
        return Err(why(row["reason"].as_str().unwrap_or("")).into());
    }
    git(
        &p.repo,
        &[
            "merge-base",
            "--is-ancestor",
            row["head"].as_str().ok_or("提交未知")?,
            scan["tip"].as_str().ok_or("目标未知")?,
        ],
    )?;
    let mut item = review::describe(&p.repo, &p.target, row, "可回收").ok_or("无法核验检出")?;
    item["external"] = json!(true);
    item["reason"] = json!("外部检出，已核验两处常用目录，仅手动清理");
    if item["eligible"] != true
        || item["active"] == true
        || selected.is_some_and(|s| {
            s["token"] != item["token"] || s["key"] != item["key"] || s["external"] != true
        })
    {
        return Err("外部检出已变化或正在使用".into());
    }
    candidate(
        None,
        state,
        p,
        &root,
        repo_scope,
        true,
        &Value::Null,
        &scan,
        row,
        Duration::from_secs(600),
        selected.is_some(),
        live,
    )?;
    Ok(item)
}
pub fn selected_external(
    state: &Path,
    p: &Policy,
    repo_scope: &Path,
    scope: &Path,
    item: &Value,
    live: impl Fn() -> bool,
) -> crate::Result<()> {
    if item["eligible"] != true || item["pending"] == true || item["external"] != true {
        return Err("未选择外部检出".into());
    }
    let current = review::current(state, item["token"].as_str().ok_or("快照已变化")?)?;
    if current["external"] != true || current["eligible"] != true {
        return Err("外部检出已保留或保护".into());
    }
    external_candidate(
        state,
        p,
        repo_scope,
        scope,
        item["path"].as_str().ok_or("缺少路径")?,
        Some(item),
        &live,
    )?;
    Ok(())
}
// One saved token only. Re-use the patrol's current policy, alternate bases,
// delivery checks and branch safeguards without refreshing unrelated rows.
pub fn selected_git(
    state: &Path,
    p: &Policy,
    scope: &Path,
    pin: Option<[u8; 32]>,
    item: &Value,
    live: impl Fn() -> bool,
) -> crate::Result<()> {
    if item["eligible"] != true || item["kind"].is_string() || item["pending"] == true {
        return Err("非可清理工作树".into());
    }
    run_inner(state, p, scope, true, pin, &[], true, live, Some(item))?;
    Ok(())
}
fn run_inner(
    state: &Path,
    p: &Policy,
    scope: &Path,
    execute: bool,
    pin: Option<[u8; 32]>,
    roots: &[PathBuf],
    assess: bool,
    live: impl Fn() -> bool,
    selected: Option<&Value>,
) -> crate::Result<Vec<String>> {
    use rusqlite::OptionalExtension;
    p.validate(scope)?;
    let db = control(state)?;
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS tree_observation(id BLOB PRIMARY KEY,body BLOB NOT NULL);
 CREATE TABLE IF NOT EXISTS tree_history(id INTEGER PRIMARY KEY, body BLOB NOT NULL);",
    )?;
    use sha2::{Digest, Sha256};
    let id = Sha256::digest(serde_json::to_vec(p)?).to_vec();
    let old: Option<Vec<u8>> = db
        .query_row("SELECT body FROM tree_observation WHERE id=?", [&id], |r| {
            r.get(0)
        })
        .optional()?;
    let prior = match old {
        Some(v) => serde_json::from_slice(&local_data(SECRET, &v, false)?)?,
        None => Value::Null,
    };
    let scan = preview(&p.repo, &p.target, scope, prior.clone())?;
    let mut notes = Vec::new();
    let mut items = vec![];
    let rows = scan["rows"].as_array().ok_or("scan")?;
    let mut bases = std::collections::BTreeMap::new();
    let mut alternatives = std::collections::BTreeMap::new();
    for row in rows.iter().skip(1) {
        if row["reason"] == "not-integrated" && !live() {
            return Err("已暂停".into());
        }
        if row["reason"] == "not-integrated"
            && let Some(branch) = row["branch"].as_str()
            && let Some(base) = creation_target(&p.repo, branch)
            && base != p.target
        {
            bases.insert(branch, base.clone());
            if !alternatives.contains_key(&base)
                && let Ok(other) = preview(&p.repo, &base, scope, Value::Null)
            {
                alternatives.insert(base, other);
            }
        }
    }
    for original in rows.iter().skip(1) {
        if selected.is_some_and(|s| s["path"] != original["path"]) {
            continue;
        }
        if !live() {
            return Err("已暂停".into());
        }
        // Inspect both saved scopes, but leave execution to an explicit selection.
        if original["reason"] == "outside-scope"
            && let Some(raw) = original["path"].as_str()
            && let Some(mut item) = review::separate(p, original, raw, roots)
        {
            item["external"] = json!(true);
            item["pending"] = json!(false);
            if assess
                && !roots
                    .iter()
                    .any(|r| review::norm(r).starts_with(review::norm(Path::new(raw))))
                && let Some(other) = roots
                    .iter()
                    .find(|r| review::norm(Path::new(raw)).starts_with(review::norm(r)))
            {
                match external_candidate(state, p, scope, other, raw, None, &live) {
                    Ok(verified) => item = verified,
                    Err(why) => item["reason"] = json!(format!("另一个常用目录 · {why}")),
                }
            }
            notes.push(format!(
                "{} · {}",
                item["branch"].as_str().unwrap_or("?"),
                item["reason"].as_str().unwrap_or("?")
            ));
            items.push(item);
            continue;
        }
        let branch = original["branch"].as_str().unwrap_or("");
        let alt = bases.get(branch).and_then(|base| {
            let other = alternatives.get(base)?;
            let found = other["rows"].as_array()?.iter().find(|r| {
                r["path"] == original["path"]
                    && r["branch"] == original["branch"]
                    && r["head"] == original["head"]
                    && r["proof"] == "local-merge-record"
                    && r["reason"] == "git-candidate"
            })?;
            Some((
                Policy {
                    target: base.clone(),
                    ..p.clone()
                },
                other,
                found,
            ))
        });
        let (p, scan, row) = match &alt {
            Some((policy, scan, row)) => (policy, *scan, *row),
            None => (p, &scan, original),
        };
        let is_base = bases
            .values()
            .any(|b| branch.strip_prefix("refs/heads/") == Some(b));
        let code = row["reason"].as_str().unwrap_or_default();
        let label = row["branch"]
            .as_str()
            .unwrap_or_else(|| row["path"].as_str().unwrap_or("?"))
            .trim_start_matches("refs/heads/");
        if let Some(item) = selected {
            if is_base
                || !(code == "git-candidate"
                    || code == "not-integrated"
                        && pin.is_some()
                        && delivery::origin(&p.repo).ok().flatten().is_some())
            {
                return Err("合并或分支状态变化".into());
            }
            let fresh = review::describe(&p.repo, &p.target, row, "可回收").ok_or("目录不可用")?;
            if fresh["token"] != item["token"]
                || fresh["key"] != item["key"]
                || fresh["eligible"] != true
                || fresh["active"] == true
            {
                return Err("文件或登记已变化".into());
            }
            candidate(
                pin,
                state,
                p,
                scope,
                scope,
                true,
                &prior,
                scan,
                row,
                Duration::from_secs(600),
                true,
                &live,
            )?;
            return Ok(vec![]);
        }
        let msg = if is_base {
            "功能集成分支，保留".into()
        } else if (execute || assess)
            && (code == "git-candidate"
                || code == "not-integrated"
                    && pin.is_some()
                    && delivery::origin(&p.repo).ok().flatten().is_some())
        {
            match candidate(
                pin,
                state,
                p,
                scope,
                scope,
                false,
                &prior,
                scan,
                row,
                Duration::from_secs(600),
                execute,
                &live,
            ) {
                Ok(_) if !execute => "可回收".into(),
                Ok((bytes, outcome)) => {
                    format!("已移除，{outcome} · {:.1} MiB", bytes as f64 / 1048576.)
                }
                Err(e) => {
                    if execute
                        && code == "git-candidate"
                        && !e.contains("未满")
                        && !e.contains("保护")
                        && !e.contains("需确认")
                    {
                        skipped(state, row["path"].as_str().unwrap_or(label), &e)?;
                    }
                    e
                }
            }
        } else {
            why(code).into()
        };
        if !msg.starts_with("已移除") {
            items.push(
                review::describe(&p.repo, &p.target, row, &msg)
                    .unwrap_or_else(|| review::registration(&p.repo, row, &msg)),
            );
        }
        notes.push(format!("{label} · {msg}"));
    }
    if selected.is_some() {
        return Err("登记已变化".into());
    }
    if notes.is_empty() {
        notes.push("没有附加工作树".into())
    }
    if live() {
        review::snapshot(state, &p.repo, items)?;
        let data = local_data(SECRET, &serde_json::to_vec(&scan)?, true)?;
        db.execute(
            "INSERT OR REPLACE INTO tree_observation VALUES(?,?)",
            rusqlite::params![id, data],
        )?;
    }
    Ok(notes)
}
pub fn log(dir: &Path, lines: Option<&[String]>) -> crate::Result<Vec<String>> {
    let db = control(dir)?;
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS tree_history(id INTEGER PRIMARY KEY, body BLOB NOT NULL);",
    )?;
    if let Some(lines) = lines {
        let data = local_data(SECRET, &serde_json::to_vec(lines)?, true)?;
        db.execute("INSERT INTO tree_history(body) VALUES(?)", [data])?;
        db.execute(
            "DELETE FROM tree_history WHERE id <= (SELECT MAX(id)-30 FROM tree_history)",
            [],
        )?;
    }
    let mut stmt = db.prepare("SELECT body FROM tree_history ORDER BY id DESC LIMIT 3")?;
    let mut out: Vec<String> = vec![];
    for bytes in stmt.query_map([], |r| r.get::<_, Vec<u8>>(0))? {
        let lines: Vec<String> = serde_json::from_slice(&local_data(SECRET, &bytes?, false)?)?;
        out.extend(lines)
    }
    Ok(out)
}
