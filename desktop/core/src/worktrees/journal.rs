//! Batch fences and read-only reconciliation of encrypted removal intents.
use super::*;
use std::collections::BTreeMap;

#[derive(Default)]
struct Batch {
    pending: BTreeMap<PathBuf, Vec<PathBuf>>,
    repos: BTreeMap<PathBuf, Baseline>,
    stop: Option<String>,
    unfinished: Option<(PathBuf, i64)>,
}
thread_local! {
    static BATCH: std::cell::RefCell<Option<Batch>> = const {std::cell::RefCell::new(None)};
}

pub(super) fn batch<T>(f: impl FnOnce() -> T) -> T {
    if BATCH.with_borrow(Option::is_some) {
        return f();
    }
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            BATCH.replace(None);
        }
    }
    let _reset = Reset;
    BATCH.replace(Some(Batch::default()));
    f()
}

fn stop(reason: &str) -> String {
    let msg = format!("{reason}。本批已停止，请检查主仓库 git status、分支和回收记录后重新扫描");
    BATCH.with_borrow_mut(|b| {
        if let Some(b) = b {
            b.stop.get_or_insert(msg.clone());
        }
    });
    msg
}

#[derive(Clone)]
struct Baseline {
    branch: String,
    head: String,
    root: [u32; 3],
    git_dir: [u32; 3],
    index: String,
    protections: String,
    local: BTreeMap<PathBuf, String>,
}

fn digest(s: &str) -> String {
    format!("{:x}", Sha256::digest(s.as_bytes()))
}

impl Baseline {
    fn read(state: &Path, repo: &Path) -> R<Self> {
        let index = digest(&git(repo, &["ls-files", "--stage", "-z"])?);
        let status = git(
            repo,
            &[
                "status",
                "--porcelain=v2",
                "--branch",
                "--no-ahead-behind",
                "-z",
                "--no-renames",
                "--untracked-files=all",
            ],
        )?;
        let mut local = BTreeMap::new();
        let (mut branch, mut head) = (None, None);
        for row in status.split_terminator('\0') {
            // Porcelain v2 distinguishes an unborn branch from an unreadable
            // HEAD. NUL-delimited records preserve spaces in local paths.
            if let Some(value) = row.strip_prefix("# branch.oid ") {
                head = Some(value.to_owned());
                continue;
            }
            if let Some(value) = row.strip_prefix("# branch.head ") {
                branch = Some(value.to_owned());
                continue;
            }
            if row.starts_with("# ") {
                continue;
            }
            let (flags, name) = if let Some(name) = row.strip_prefix("? ") {
                ("??", name)
            } else if row.starts_with("1 ") {
                (
                    row.get(2..4).ok_or("状态格式未知")?,
                    row.splitn(9, ' ').nth(8).ok_or("改动路径未知")?,
                )
            } else {
                return Err("合并冲突或状态未知".into());
            };
            let path = repo.join(name);
            let meta = match fs::symlink_metadata(&path) {
                Ok(m) if m.is_dir() => "directory".to_owned(),
                Ok(m) => format!("{:?}:{}:{}", key(&path)?, m.len(), m.last_write_time()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => "absent".to_owned(),
                Err(_) => return Err("本地改动不可读".into()),
            };
            local.insert(path, format!("{flags}:{meta}"));
        }
        let protections = review::protection_stamp(state).map_err(|_| "保护规则不可读")?;
        Ok(Self {
            branch: branch.ok_or("主分支未知")?,
            head: head.ok_or("主提交未知")?,
            index,
            protections,
            local,
            root: key(repo)?,
            git_dir: key(&repo.join(".git"))?,
        })
    }
    fn compare(&self, now: &Self, removed: Option<&Path>) -> R<()> {
        let mut diff = vec![];
        if self.root != now.root || self.git_dir != now.git_dir {
            diff.push("目录身份".to_owned());
        }
        if self.branch != now.branch || self.head != now.head {
            diff.push(format!("分支或提交 {} → {}", self.branch, now.branch));
        }
        if self.index != now.index {
            diff.push("暂存区".to_owned());
        }
        if self.protections != now.protections {
            diff.push("保护规则".to_owned());
        }
        for path in self
            .local
            .keys()
            .chain(now.local.keys())
            .collect::<std::collections::BTreeSet<_>>()
        {
            if self.local.get(path) == now.local.get(path) {
                continue;
            }
            if removed.is_some_and(|r| path.starts_with(r))
                && !now.local.contains_key(path)
                && self.local.get(path).is_some_and(|v| v.starts_with("??:"))
            {
                continue;
            }
            diff.push(format!("本地改动 {}", path.display()));
            if diff.len() >= 6 {
                break;
            }
        }
        if diff.is_empty() {
            Ok(())
        } else {
            Err(stop(&format!("主仓库变化：{}", diff.join("、"))))
        }
    }
}

pub(super) struct Fence {
    repo: PathBuf,
    target: PathBuf,
    before: Baseline,
    armed: bool,
    db: rusqlite::Connection,
    row: i64,
}

fn seal(entry: &Value) -> R<Vec<u8>> {
    local_data(SECRET, entry.to_string().as_bytes(), true).map_err(|_| stop("无法加密记录"))
}

// The desktop serializes batches. Load unresolved paths once. A new
// unfinished intent stops the rest of the batch in Fence::drop.
fn check_pending(state: &Path, target: &Path) -> R<()> {
    let overlaps = |paths: &Vec<PathBuf>| paths.iter().any(|path| review::overlap(path, target));
    let known = BATCH.with_borrow(|b| b.as_ref()?.pending.get(state).map(overlaps));
    let blocked = if let Some(blocked) = known {
        blocked
    } else {
        let paths = activity(state)
            .map_err(|_| stop("无法读取回收记录"))?
            .into_iter()
            .filter(|v| v["pending"] == true)
            .map(|v| {
                v["path"]
                    .as_str()
                    .map(PathBuf::from)
                    .ok_or_else(|| stop("回收记录缺少路径"))
            })
            .collect::<R<Vec<_>>>()?;
        let blocked = overlaps(&paths);
        BATCH.with_borrow_mut(|b| {
            if let Some(b) = b {
                b.pending.insert(state.to_owned(), paths);
            }
        });
        blocked
    };
    if blocked {
        return Err(stop("存在尚未核实的删除记录，禁止重复处理"));
    }
    Ok(())
}

impl Fence {
    pub(super) fn begin(state: &Path, repo: &Path, target: &Path, entry: &mut Value) -> R<Self> {
        if let Some(reason) = BATCH.with_borrow(|b| b.as_ref().and_then(|b| b.stop.clone())) {
            return Err(reason);
        }
        let common = git(
            repo,
            &["rev-parse", "--path-format=absolute", "--git-common-dir"],
        )?;
        let common = checked_dir(Path::new(&common))?;
        let primary = common
            .parent()
            .filter(|_| common.file_name().is_some_and(|n| n == ".git"))
            .ok_or("主仓库未知")?;
        if primary.starts_with(target) || target.starts_with(&common) {
            return Err("主仓库或登记目录不可清理".into());
        }
        check_pending(state, target)?;
        let before = Baseline::read(state, primary).map_err(|e| stop(&e))?;
        let previous = BATCH.with_borrow(|b| b.as_ref()?.repos.get(primary).cloned());
        if let Some(previous) = previous {
            previous.compare(&before, None)?;
        }
        entry["baseline"] = json!({"branch":before.branch,"head":before.head,"index":before.index,
            "local":digest(&json!(before.local).to_string()),"protection":before.protections,
            "root":before.root,"common":before.git_dir});
        entry["directoryId"] = json!(key(target)?);
        entry["drive"] = json!(
            target
                .to_string_lossy()
                .trim_start_matches(r"\\?\")
                .split('\\')
                .next()
        );
        entry["freeBefore"] = json!(available(target));
        entry["pathBefore"] = json!(true);
        if let Some(admin) = entry["admin"].as_str() {
            if present(Path::new(admin)) != Some(true) {
                return Err(stop("移除前未核实 Git 登记"));
            }
            entry["registeredBefore"] = json!(true);
        }
        tag(entry);
        entry["pending"] = json!(true);
        let db = removals(state).map_err(|_| stop("回收记录不可用"))?;
        db.execute("INSERT INTO tree_removals(body) VALUES(?)", [seal(entry)?])
            .map_err(|_| stop("无法登记删除意图，已保留"))?;
        BATCH.with_borrow_mut(|b| {
            if let Some(batch) = b {
                batch.unfinished = Some((target.to_owned(), db.last_insert_rowid()))
            }
        });
        Ok(Self {
            row: db.last_insert_rowid(),
            db,
            repo: primary.to_owned(),
            target: target.to_owned(),
            before,
            armed: true,
        })
    }

    fn check(&self, state: &Path) -> R<Baseline> {
        let after = Baseline::read(state, &self.repo).map_err(|e| stop(&e))?;
        self.before.compare(&after, Some(&self.target))?;
        Ok(after)
    }

    pub(super) fn verify(&self, state: &Path) -> R<()> {
        self.check(state).map(drop)
    }

    fn update(&self, entry: &Value) -> R<()> {
        if self
            .db
            .execute(
                "UPDATE tree_removals SET body=? WHERE id=?",
                rusqlite::params![seal(entry)?, self.row],
            )
            .map_err(|_| stop("结果未能写入"))?
            != 1
        {
            return Err(stop("回收记录缺失"));
        }
        Ok(())
    }

    pub(super) fn interrupted(self, entry: &Value) -> R<()> {
        self.update(entry)
    }

    pub(super) fn finish(mut self, state: &Path, mut entry: Value) -> R<()> {
        let after = self.check(state)?;
        measurements(&mut entry, &self.target);
        if entry["registeredBefore"] == true && entry["registeredAfter"] != false {
            return Err(stop("Git 登记移除结果未核实"));
        }
        entry["pending"] = json!(false);
        self.update(&entry)?;
        BATCH.with_borrow_mut(|b| {
            if let Some(b) = b {
                b.unfinished = None;
                b.repos.insert(self.repo.clone(), after);
            }
        });
        self.armed = false;
        Ok(())
    }
}
impl Drop for Fence {
    fn drop(&mut self) {
        if self.armed {
            stop("上一项未核实");
        }
    }
}

fn measurements(entry: &mut Value, path: &Path) {
    let after = path.parent().and_then(available);
    entry["freeAfter"] = json!(after);
    entry["freed"] = json!(entry["freeBefore"].as_i64().zip(after).map(|(a, b)| b - a));
    entry["pathAfter"] = json!(present(path));
    if let Some(admin) = entry["admin"].as_str() {
        entry["registeredAfter"] = json!(present(Path::new(admin)));
    }
}

// Before an intent was written the action was skipped. Once an intent exists,
// retain that same pending row for reconciliation instead of logging a skip.
pub(super) fn record_failure(state: &Path, path: &Path, reason: &str) -> crate::Result<bool> {
    let id = BATCH.with_borrow_mut(|b| {
        let batch = b.as_mut()?;
        let (target, id) = batch.unfinished.as_ref()?;
        if review::norm(target) != review::norm(path) {
            return None;
        }
        let row = *id;
        batch.unfinished = None;
        Some(row)
    });
    let Some(id) = id else { return Ok(false) };
    let db = removals(state)?;
    let bytes: Vec<u8> = db.query_row("SELECT body FROM tree_removals WHERE id=?", [id], |r| {
        r.get(0)
    })?;
    let mut entry: Value = serde_json::from_slice(&local_data(SECRET, &bytes, false)?)?;
    if entry["pending"] != true {
        return Err("回收记录已变化".into());
    }
    entry["failed"] = json!(true);
    entry["reason"] = json!(reason);
    measurements(&mut entry, path);
    db.execute(
        "UPDATE tree_removals SET body=? WHERE id=?",
        rusqlite::params![seal(&entry)?, id],
    )?;
    Ok(true)
}

fn present(path: &Path) -> Option<bool> {
    // Git can remove .git/worktrees when its last entry disappears. Check
    // each component from the volume down; an offline root is not absence.
    let mut parts = path.ancestors().collect::<Vec<_>>().into_iter().rev();
    let mut pins = crate::scan::local_directory(parts.next()?).ok()?;
    for p in parts {
        match crate::scan::open(p, true) {
            Ok(pin) => pins.push(pin),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Some(false),
            Err(_) => return None,
        }
    }
    Some(true)
}

// A missing directory alone cannot prove branch removal or successful completion.
// Never run Git, replay cleanup or restore data when displaying the journal.
pub(super) fn reconcile(row: &mut Value) {
    if row["pending"] != true {
        return;
    }
    let Some(raw) = row["path"].as_str() else {
        return;
    };
    let path = Path::new(raw);
    let status = match (
        present(path),
        row["admin"].as_str().and_then(|a| present(Path::new(a))),
    ) {
        (Some(true), Some(false)) => "Git 登记已移除，目录仍有残留",
        (Some(false), Some(true)) => "目录已移除，Git 登记仍在",
        (Some(false), Some(false)) => "目录和 Git 登记已移除，分支待核实",
        (Some(false), None) => "目录已不存在，结果待核实",
        (Some(true), _) if key(path).is_ok_and(|id| json!(id) == row["directoryId"]) => {
            "原目录仍在，可能部分清理"
        }
        _ => "身份或状态未知",
    };
    row["reconciliation"] = json!(format!(
        "{status}。已停止重试，请核对目录、分支和 git status"
    ));
}
