//! Opt-in per-repository patrol. Only Git removes a checkout. Branches stay intact.
use super::*;
use crate::{coordinator::local_data, reports::plan::Id, store::control};
use serde::{Deserialize, Serialize};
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
    let f = file(p, false)?;
    let mut i = BY_HANDLE_FILE_INFORMATION::default();
    if unsafe { GetFileInformationByHandle(f.as_raw_handle(), &mut i) } == 0 {
        return Err("身份未知".into());
    }
    Ok([i.dwVolumeSerialNumber, i.nFileIndexHigh, i.nFileIndexLow])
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
        let repo = real(repo)?;
        if !repo.starts_with(real(folder)?)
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
fn idle(dir: &Path, root: &Path, grace: Duration, budget: &mut usize) -> R<u64> {
    // An exclusive directory handle also blocks our own read_dir on Windows.
    drop(file(dir, true)?);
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
        if m.is_dir() {
            total += idle(&p, root, grace, budget)?
        } else {
            let _f = file(&p, true)?;
            if recent(&p, grace)? {
                return Err("近期仍有活动".into());
            }
            total += m.len();
        }
    }
    Ok(total)
}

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
    if crate::tools::docker::checkout_mounted(dir, live).map_err(|_| "Docker 挂载状态未知")? {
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
pub fn history(state: &Path) -> crate::Result<Vec<Value>> {
    let db = removals(state)?;
    let mut stmt = db.prepare("SELECT body FROM tree_removals ORDER BY id DESC LIMIT 500")?;
    let mut out = Vec::new();
    for bytes in stmt.query_map([], |r| r.get::<_, Vec<u8>>(0))? {
        out.push(serde_json::from_slice(&local_data(
            SECRET, &bytes?, false,
        )?)?);
    }
    Ok(out)
}

// Removing a checkout and deleting a ref have different proof requirements.
// Never discard unique commits, even if a squash produced identical files.
fn remove_local_branch(
    p: &Policy,
    branch: &str,
    head: &str,
    tip: &str,
    live: &impl Fn() -> bool,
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
    if target(repo)? != p.target || git(repo, &["rev-parse", "--verify", &target_ref])? != tip {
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
    // Git performs its own checked-out, upstream and merge checks and removes
    // the local branch configuration. Do not retry with force or a remote flag.
    git(repo, &["branch", "--delete", "--", name]).map_err(|_| "Git 安全检查未通过")?;
    Ok(())
}

fn candidate(
    pin: Option<[u8; 32]>,
    state: &Path,
    p: &Policy,
    scope: &Path,
    prior: &Value,
    scan: &Value,
    row: &Value,
    grace: Duration,
    live: &impl Fn() -> bool,
) -> R<(u64, String)> {
    let raw = row["path"].as_str().ok_or("目录未知")?;
    let dir = real(Path::new(raw))?;
    if !dir.starts_with(real(scope)?)
        || p.repo.starts_with(&dir)
        || dir.starts_with(p.repo.join(".git"))
    {
        return Err("越界".into());
    }
    let admin = PathBuf::from(row["identity"][1].as_str().ok_or("登记未知")?);
    if admin.parent() != Some(p.repo.join(".git/worktrees").as_path()) {
        return Err("登记不匹配".into());
    }
    let id = key(&dir)?;
    for f in ["HEAD", "logs/HEAD", "index"] {
        let path = admin.join(f);
        if path.try_exists().map_err(|_| "活动未知")? && recent(&path, grace)? {
            return Err("近期仍有 Git 活动".into());
        }
    }
    let size = idle(&dir, &dir, grace, &mut 200000)?;
    if !live() {
        return Err("已暂停".into());
    }
    resources(state, &dir, live)?;
    let authority = delivery::check(p, &dir, scan, row, pin, live)?;
    p.validate(scope)?;
    if target(&p.repo)? != p.target {
        return Err("集成分支已变化".into());
    }
    if delivery::check(p, &dir, scan, row, pin, live)? != authority {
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
    let db = removals(state).map_err(|_| "无法保存删除记录")?;
    let branch = row["branch"].as_str().ok_or("分支未知")?;
    let head = row["head"].as_str().ok_or("提交未知")?;
    let tip = scan["tip"].as_str().ok_or("目标未知")?;
    let mut entry = json!({
        "repo":p.repo.to_string_lossy().trim_start_matches(r"\\?\"),
        "branch":branch.trim_start_matches("refs/heads/"),"head":head,
        "path":raw,"bytes":size,"branchDeleted":false,"branchReason":"未执行分支删除",
        "time":SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_secs()
    });
    let seal =
        |v: &Value| local_data(SECRET, v.to_string().as_bytes(), true).map_err(|_| "无法加密记录");
    let body = seal(&entry)?;
    if idle(&dir, &dir, grace, &mut 200000)? != size || key(&dir)? != id || !live() {
        return Err("目录变化或已暂停".into());
    }
    git(&p.repo, &["worktree", "remove", "--", raw]).map_err(|_| "Git 拒绝移除，稍后复查")?;
    db.execute("INSERT INTO tree_removals(body) VALUES(?)", [body])
        .map_err(|_| "已移除，但未能写入历史")?;
    let record = db.last_insert_rowid();
    if dir.try_exists().unwrap_or(true)
        || row["head"] != git(&p.repo, &["rev-parse", "--verify", branch])?
        || git(&p.repo, &["worktree", "list", "--porcelain", "-z"])?
            .split("\0\0")
            .any(|r| field(r, "worktree ") == Some(raw))
    {
        return Err("操作后核验未通过，请检查 Git".into());
    }
    let outcome = match remove_local_branch(p, branch, head, tip, live) {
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
    db.execute(
        "UPDATE tree_removals SET body=? WHERE id=?",
        rusqlite::params![seal(&entry)?, record],
    )
    .map_err(|_| "已移除，但未能更新分支记录")?;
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
    for row in scan["rows"].as_array().ok_or("scan")?.iter().skip(1) {
        if !live() {
            return Err("已暂停".into());
        }
        let code = row["reason"].as_str().unwrap_or_default();
        let label = row["branch"]
            .as_str()
            .unwrap_or_else(|| row["path"].as_str().unwrap_or("?"))
            .trim_start_matches("refs/heads/");
        let msg = if execute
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
                &prior,
                &scan,
                row,
                Duration::from_secs(600),
                &live,
            ) {
                Ok((bytes, outcome)) => {
                    format!("已移除，{outcome} · {:.1} MiB", bytes as f64 / 1048576.)
                }
                Err(e) => e,
            }
        } else {
            why(code).into()
        };
        notes.push(format!("{label} · {msg}"));
    }
    if notes.is_empty() {
        notes.push("没有附加工作树".into())
    }
    if live() {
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
