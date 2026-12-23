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
impl Policy {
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
fn candidate(
    p: &Policy,
    scope: &Path,
    prior: &Value,
    scan: &Value,
    row: &Value,
    grace: Duration,
    live: &impl Fn() -> bool,
) -> R<u64> {
    let raw = row["path"].as_str().ok_or("目录未知")?;
    let dir = real(Path::new(raw))?;
    if !dir.starts_with(real(scope)?)
        || p.repo.starts_with(&dir)
        || dir.starts_with(p.repo.join(".git"))
    {
        return Err("越界".into());
    }
    if p.repo
        .join(".witchup/project.yaml")
        .try_exists()
        .unwrap_or(true)
        || dir
            .join(".witchup/project.yaml")
            .try_exists()
            .unwrap_or(true)
        || dir.starts_with(p.repo.join(".witchup"))
    {
        return Err("Hub 项目由原有工单交付流程核验".into());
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
    p.validate(scope)?;
    let check = preview(&p.repo, &p.target, scope, prior.clone())?;
    if check["tip"] != scan["tip"]
        || !check["rows"].as_array().is_some_and(|a| a.contains(row))
        || key(&dir)? != id
    {
        return Err("复查时状态改变".into());
    }
    if idle(&dir, &dir, grace, &mut 200000)? != size || !live() {
        return Err("目录变化或已暂停".into());
    }
    git(&p.repo, &["worktree", "remove", "--", raw]).map_err(|_| "Git 拒绝移除，稍后复查")?;
    let branch = row["branch"].as_str().ok_or("分支未知")?;
    if dir.try_exists().unwrap_or(true)
        || row["head"] != git(&p.repo, &["rev-parse", "--verify", branch])?
        || git(&p.repo, &["worktree", "list", "--porcelain", "-z"])?
            .split("\0\0")
            .any(|r| field(r, "worktree ") == Some(raw))
    {
        return Err("操作后核验未通过，请检查 Git".into());
    }
    Ok(size)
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
        let msg = if execute && code == "git-candidate" {
            match candidate(
                p,
                scope,
                &prior,
                &scan,
                row,
                Duration::from_secs(600),
                &live,
            ) {
                Ok(bytes) => format!("已移除，保留分支 · {:.1} MiB", bytes as f64 / 1048576.),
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
