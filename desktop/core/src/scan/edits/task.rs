//! Explicit local task scope. Never inherits authority from a model or a Hub text request.
use super::*;
mod actions;
pub mod stale;
use std::process::Command;
use std::time::{Duration, Instant};

pub(crate) fn git(repo: &Path, args: &[&str]) -> Result<String> {
    let out = Command::new(r"C:\Program Files\Git\cmd\git.exe")
        .current_dir(repo)
        .env_clear()
        .env("SystemRoot", std::env::var("SystemRoot")?)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "NUL")
        .env("GIT_ALLOW_PROTOCOL", "")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .args([
            "-c",
            "core.hooksPath=NUL",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "submodule.recurse=false",
            "-c",
            "core.symlinks=false",
            "-c",
            "maintenance.auto=false",
        ])
        .args(args)
        .output()?;
    if !out.status.success() {
        return Err("Git operation refused".into());
    }
    if args.starts_with(&["worktree", "prune", "--dry-run"]) {
        return Ok(format!(
            "{}\n{}",
            String::from_utf8(out.stdout)?,
            String::from_utf8(out.stderr)?
        ));
    }
    Ok(String::from_utf8(out.stdout)?.trim_end().to_owned())
}
fn config(repo: &Path) -> Result<File> {
    let f = open(&repo.join(".git/config"), false)?;
    let names = git(
        repo,
        &[
            "config",
            "--no-includes",
            "--file",
            ".git/config",
            "--name-only",
            "--list",
        ],
    )?;
    if names.lines().any(|key| {
        [
            "include",
            "filter.",
            "extensions.",
            "core.worktree",
            "core.sparsecheckout",
            "remote.origin.promisor",
        ]
        .iter()
        .any(|bad| key.to_ascii_lowercase().starts_with(bad))
    }) {
        return Err("unsupported repository configuration".into());
    }
    Ok(f)
}
// An interrupted operation stays unconfirmed. The encrypted entry locates
// the original and the backup without storing text or reusable authority.
fn intent(
    state: &Path,
    branch: &str,
    action: &str,
    details: serde_json::Value,
) -> Result<(Connection, i64)> {
    let c = control(state)?;
    c.execute_batch("CREATE TABLE IF NOT EXISTS local_tree_log(id INTEGER PRIMARY KEY, at INTEGER DEFAULT(unixepoch()), task TEXT NOT NULL, action TEXT NOT NULL, sealed BLOB NOT NULL, verified INTEGER DEFAULT 0)")?;
    let sealed = local_data(
        Sha256::digest(branch).into(),
        &serde_json::to_vec(&details)?,
        true,
    )?;
    c.execute(
        "INSERT INTO local_tree_log(task,action,sealed) VALUES(?,?,?)",
        params![branch, action, sealed],
    )?;
    let id = c.last_insert_rowid();
    Ok((c, id))
}
fn verified((c, id): (Connection, i64)) -> Result<()> {
    if c.execute(
        "UPDATE local_tree_log SET verified=1 WHERE id=? AND verified=0",
        [id],
    )? != 1
    {
        return Err("missing intent".into());
    }
    Ok(())
}
pub struct TaskTree {
    repo: PathBuf,
    root: PathBuf,
    branch: String,
    head: String,
    marker: String,
    identity: [u8; 32],
    until: Instant,
    _pins: Vec<File>,
    _config: File,
}
// Retry only a failed read. A successful read of an unexpected ref is final.
fn read_ref(
    live: &impl Fn() -> bool,
    label: &'static str,
    mut read: impl FnMut() -> Result<String>,
) -> Result<String> {
    for delay in [0, 100, 300] {
        if delay != 0 {
            std::thread::sleep(Duration::from_millis(delay));
        }
        if !live() {
            return Err("expired".into());
        }
        match read() {
            Ok(value) => return Ok(value),
            Err(err) if err.to_string() == "Git operation refused" => continue,
            Err(err) => return Err(err),
        }
    }
    Err(label.into())
}

#[test]
fn retry_ref_reads_only_on_command_failure() {
    let mut calls = 0;
    let value = read_ref(&|| true, "ref", || {
        calls += 1;
        if calls == 1 {
            return Err("Git operation refused".into());
        }
        Ok("unexpected".into())
    })
    .unwrap();
    assert_eq!(calls, 2);
    assert_eq!(value, "unexpected");
    assert!(read_ref(&|| false, "ref", || panic!("revoked")).is_err());
    let mut denied = 0;
    assert!(
        read_ref(&|| true, "ref", || {
            denied += 1;
            Err("tree changed".into())
        })
        .is_err()
    );
    assert_eq!(denied, 1);
}

impl TaskTree {
    pub fn path(&self) -> &Path {
        &self.root
    }
    pub fn prepare(
        state: &Path,
        repo: &Path,
        parent: &Path,
        confirm: impl FnOnce(&str) -> bool,
        live: impl Fn() -> bool,
    ) -> Result<Self> {
        Self::prepare_inner(state, repo, parent, |m| Ok(confirm(m)), live, false, None)
    }
    /// Only create and record the location. This grants no editing or deletion rights.
    pub fn prepare_delegated(
        state: &Path,
        repo: &Path,
        confirm: impl FnOnce(&str) -> bool,
        live: impl Fn() -> bool,
    ) -> Result<PathBuf> {
        let parent = repo.join(".wumode").join("worktrees");
        let tree = Self::prepare_inner(state, repo, &parent, |m| Ok(confirm(m)), live, true, None)?;
        crate::review::CheckoutRemoval::created(state, &tree.root, repo, tree.identity)?;
        Ok(tree.root)
    }
    pub(crate) fn mobile(
        state: &Path,
        repo: &Path,
        base: &str,
        branch: &str,
        claim: impl FnOnce() -> Result<()>,
        live: impl Fn() -> bool,
    ) -> Result<Self> {
        let parent = repo.join(".wumode").join("worktrees");
        local_directory(repo)?;
        for p in [repo.join(".wumode"), parent.clone()] {
            if !p.try_exists()? {
                std::fs::create_dir(&p)?;
            }
            local_directory(&p)?;
        }
        let tree = Self::prepare_inner(
            state,
            repo,
            &parent,
            |_| claim().map(|_| true),
            live,
            true,
            Some((base, branch)),
        )?;
        // A mobile dispatch never grants cleanup rights. Retain the checkout for review.
        Ok(tree)
    }
    pub(crate) fn checkpoint(&self) -> serde_json::Value {
        serde_json::json!({"root":self.root,"head":self.head,"branch":self.branch,"marker":self.marker,"identity":self.identity})
    }
    pub(crate) fn reopen_mobile(
        state: &Path,
        repo: &Path,
        saved: &serde_json::Value,
        live: &impl Fn() -> bool,
    ) -> Result<Self> {
        if !cfg!(any(debug_assertions, feature = "local-rc")) || !live() || cleanup::blocked(repo) {
            return Err("scope".into());
        }
        let parent = {
            let current = repo.join(".wumode").join("worktrees");
            let saved_root = PathBuf::from(saved["root"].as_str().ok_or("root")?);
            if saved_root.parent() == Some(current.as_path()) {
                current
            } else {
                repo.join(".witchup").join("worktrees")
            }
        };
        let root = PathBuf::from(saved["root"].as_str().ok_or("root")?);
        if root.parent() != Some(parent.as_path())
            || !root
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|s| s.starts_with("task-"))
        {
            return Err("checkout".into());
        }
        let mut pins = local_directory(repo)?;
        pins.extend(local_directory(&parent)?);
        Ledger::require_idle(state, &pins)?;
        let location = parent.canonicalize()?;
        if location != repo.canonicalize()?.join(".wumode").join("worktrees")
            && location != repo.canonicalize()?.join(".witchup").join("worktrees")
            || state.canonicalize()?.starts_with(&location)
            || cleanup::exclusions(state)?
                .iter()
                .any(|e| e.starts_with(&location) || location.starts_with(e))
        {
            return Err("protected parent".into());
        }
        allowed(
            state,
            &Grant::local(repo, &[state.to_owned()], false)?,
            repo,
        )?;
        pins.extend(local_directory(&repo.join(".git"))?);
        pins.extend(local_directory(&root)?);
        let t = Self {
            repo: repo.into(),
            root,
            branch: serde_json::from_value(saved["branch"].clone())?,
            head: serde_json::from_value(saved["head"].clone())?,
            marker: serde_json::from_value(saved["marker"].clone())?,
            identity: serde_json::from_value(saved["identity"].clone())?,
            until: Instant::now() + Duration::from_secs(900),
            _pins: pins,
            _config: config(repo)?,
        };
        t.check(live)?;
        Ok(t)
    }
    fn prepare_inner(
        state: &Path,
        repo: &Path,
        parent: &Path,
        confirm: impl FnOnce(&str) -> Result<bool>,
        live: impl Fn() -> bool,
        nested: bool,
        mobile: Option<(&str, &str)>,
    ) -> Result<Self> {
        if !cfg!(any(debug_assertions, feature = "local-rc"))
            || !live()
            || repo.starts_with(parent)
            || (!nested && parent.starts_with(repo))
            || cleanup::blocked(repo)
            || (!nested && cleanup::blocked(parent))
        {
            return Err("invalid scope".into());
        }
        let mut pins = local_directory(repo)?;
        pins.extend(local_directory(parent)?);
        Ledger::require_idle(state, &pins)?;
        if nested {
            let location = parent.canonicalize()?;
            if location != repo.canonicalize()?.join(".wumode").join("worktrees")
            && location != repo.canonicalize()?.join(".witchup").join("worktrees")
                || state.canonicalize()?.starts_with(&location)
                || cleanup::exclusions(state)?
                    .iter()
                    .any(|e| e.starts_with(&location) || location.starts_with(e))
            {
                return Err("protected parent".into());
            }
        }
        for p in [repo, parent].into_iter().take(if nested { 1 } else { 2 }) {
            let g = Grant::local(p, &[state.to_owned()], false)?;
            allowed(state, &g, p)?;
        }
        pins.extend(local_directory(&repo.join(".git"))?);
        let cfg = config(repo)?;
        let head = git(repo, &["rev-parse", "--verify", "HEAD^{commit}"])?;
        if head.len() != 40
            || !head.bytes().all(|b| b.is_ascii_hexdigit())
            || git(repo, &["rev-parse", "--is-inside-work-tree"])? != "true"
        {
            return Err("missing baseline".into());
        }
        let id: String =
            control(state)?.query_row("SELECT lower(hex(randomblob(16)))", [], |r| r.get(0))?;
        let branch = if let Some((base, name)) = mobile {
            if base != head
                || !name.starts_with("codex/")
                || name.len() > 120
                || !name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"/._-".contains(&b))
            {
                return Err("invalid mobile baseline".into());
            }
            git(repo, &["check-ref-format", "--branch", name])?;
            if !git(repo, &["branch", "--list", name])?.is_empty() {
                return Err("branch exists".into());
            }
            name.to_owned()
        } else {
            format!("codex/task-{id}")
        };
        let root = parent.join(format!("task-{id}"));
        let target = root.to_str().ok_or("path")?;
        if !confirm(&format!(
            "从已提交版本 {head} 建立本机任务分支 {branch}？\n{}\n{target}\n不带入未提交修改，不推送。",
            repo.display()
        ))? || !live()
            || root.try_exists()?
            || git(repo, &["rev-parse", "HEAD"])? != head
        {
            return Err("cancelled or changed".into());
        }
        let audit = intent(
            state,
            &branch,
            "prepare",
            serde_json::json!([repo, target, head]),
        )?;
        if !live() {
            return Err("cancelled".into());
        }
        git(
            repo,
            &["worktree", "add", "-b", &branch, "--", target, &head],
        )?;
        pins.extend(local_directory(&root)?);
        let identity = checkout_identity(&open(&root, true)?)?;
        let marker = std::fs::read_to_string(root.join(".git"))?;
        let t = Self {
            repo: repo.into(),
            root,
            branch,
            head,
            marker,
            identity,
            until: Instant::now() + Duration::from_secs(900),
            _pins: pins,
            _config: cfg,
        };
        t.check(&live)?;
        verified(audit)?;
        Ok(t)
    }
    pub(crate) fn check(&self, live: &impl Fn() -> bool) -> Result<()> {
        if !live()
            || Instant::now() >= self.until
            || checkout_identity(&open(&self.root, true)?)? != self.identity
        {
            return Err("expired".into());
        }
        let mut marker = open(&self.root.join(".git"), false)?;
        if links(&marker)? != 1
            || read(&mut marker)? != self.marker
            || read_ref(live, "无法读取工作树分支", || {
                git(&self.root, &["symbolic-ref", "--short", "HEAD"])
            })? != self.branch
            || read_ref(live, "无法读取工作树 HEAD", || {
                git(&self.root, &["rev-parse", "HEAD"])
            })? != self.head
            || read_ref(live, "无法读取仓库任务分支", || {
                git(
                    &self.repo,
                    &["rev-parse", &format!("refs/heads/{}", self.branch)],
                )
            })? != self.head
            || !live()
        {
            return Err("tree changed".into());
        }
        Ok(())
    }

    pub fn edit(
        &self,
        state: &Path,
        name: &str,
        action: &str,
        next: &str,
        confirm: impl FnOnce(&str) -> bool,
        live: impl Fn() -> bool,
    ) -> Result<String> {
        self.check(&live)?;
        let mut path = self.root.clone();
        let mut parts = name.split('/').peekable();
        let reserved = regex::Regex::new(r"(?i)^(con|nul|prn|aux|com[0-9]|lpt[0-9])(\.|$)")?;
        while let Some(part) = parts.next() {
            if part.is_empty()
                || part.starts_with('.')
                || part.ends_with(['.', ' '])
                || part.len() > 150
                || !part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
                || reserved.is_match(part)
            {
                return Err("invalid segment".into());
            }
            if parts.peek().is_none() {
                path = target(&path, part)?
            } else {
                path.push(part)
            }
        }
        let parent = path.parent().ok_or("parent")?;
        let grant = Grant::local(parent, &[state.to_owned()], false)?;
        allowed(state, &grant, &path)?;
        validate(next)?;
        let (verb, old) = match action {
            "add" if !path.try_exists()? => ("新增", None),
            "replace" | "remove" => {
                let mut file = pinned(&path, false)?;
                let text = read(&mut file)?;
                if (action == "remove" && !next.is_empty()) || (action == "replace" && text == next)
                {
                    return Err("invalid change".into());
                }
                (
                    if action == "replace" {
                        "覆盖"
                    } else {
                        "撤下"
                    },
                    Some((checkout_identity(&file)?, digest(&text))),
                )
            }
            _ => return Err("unsupported action".into()),
        };
        let before = old.as_ref().map_or("无", |x| x.1.as_str());
        let after = if action == "remove" {
            "无".to_owned()
        } else {
            digest(next)
        };
        let deadline = Instant::now() + Duration::from_secs(120);
        let valid = || live() && Instant::now() < deadline && Instant::now() < self.until;
        if !valid()
            || !confirm(&format!(
                "仅本次{verb} {}？\n{}\n原 SHA-256 {before}\n新 SHA-256 {after}\n新内容 {} 字节。旧文件保留为工作树外独立备份。",
                path.display(),
                self.branch,
                next.len()
            ))
        {
            return Err("not approved".into());
        }
        self.check(&valid)?;
        allowed(state, &grant, &path)?;
        let mut stage = if action != "remove" {
            let mut f = tempfile::NamedTempFile::new_in(parent)?;
            f.write_all(next.as_bytes())?;
            f.as_file().sync_all()?;
            Some(f)
        } else {
            None
        };
        let suffix: String =
            control(state)?.query_row("SELECT lower(hex(randomblob(16)))", [], |r| r.get(0))?;
        let backup = self
            .root
            .parent()
            .ok_or("parent")?
            .join(format!(".wumode-held-{suffix}"));
        let audit = intent(
            state,
            &self.branch,
            action,
            serde_json::json!([path, backup, before, after, self.head]),
        )?;
        self.check(&valid)?;
        let mut previous = None;
        if let Some((id, sha)) = old {
            let mut file = File::options()
                .access_mode(FILE_GENERIC_READ | DELETE)
                .share_mode(0)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
                .open(&path)?;
            if checkout_identity(&file)? != id
                || links(&file)? != 1
                || file.metadata()?.file_attributes()
                    & (BLOCK
                        | FILE_ATTRIBUTE_REPARSE_POINT
                        | FILE_ATTRIBUTE_HIDDEN
                        | FILE_ATTRIBUTE_SYSTEM)
                    != 0
                || digest(&read(&mut file)?) != sha
                || !valid()
            {
                return Err("stale".into());
            }
            cleanup::rename(&file, &backup)?;
            previous = Some(file);
        }
        let mut commit = || -> Result<()> {
            if !valid() {
                return Err("revoked".into());
            }
            if let Some(f) = stage.take() {
                f.persist_noclobber(&path)?;
            }
            Ok(())
        };
        if let Err(e) = commit() {
            if let Some(file) = previous {
                cleanup::rename(&file, &path)?
            }
            return Err(e);
        }
        if action == "remove" {
            if path.try_exists()? {
                return Err("conflict".into());
            }
        } else if read(&mut pinned(&path, false)?)? != next {
            return Err("verification failed".into());
        }
        self.check(&valid)?;
        verified(audit)?;
        Ok(if previous.is_some() {
            format!("已{verb} {name}，备份 {}", backup.display())
        } else {
            format!("已{verb} {name}")
        })
    }
}

#[test]
fn task_tree_roundtrip() -> Result<()> {
    let tmp = tempfile::Builder::new().prefix("wu-task-").tempdir()?;
    let base = tmp.path();
    let repo = base.join("repo");
    let parent = base.join("jobs");
    let state = base.join("state");
    for p in [&repo, &parent, &state] {
        fs::create_dir(p)?
    }
    git(&repo, &["init", "-b", "main"])?;
    fs::create_dir(repo.join("src"))?;
    fs::write(repo.join("src/demo.rs"), "before")?;
    git(&repo, &["add", "."])?;
    git(
        &repo,
        &[
            "-c",
            "user.name=test",
            "-c",
            "user.email=test@example.invalid",
            "commit",
            "-m",
            "fixture",
        ],
    )?;
    assert!(TaskTree::prepare(&state, &repo, &parent, |_| false, || true).is_err());
    assert_eq!(fs::read_dir(&parent)?.count(), 0);
    let mut t = TaskTree::prepare(&state, &repo, &parent, |_| true, || true)?;
    let path = t.root.join("src/demo.rs");
    if crate::names::env_var("WUMODE_TEST_CHECKOUT", "WITCHUP_TEST_CHECKOUT").as_deref() == Ok("disposable-edit") {
        let model = TaskTree::prepare(&state, &repo, &parent, |_| true, || true)?;
        let result = model.codex(
            &state,
            "Create only a new file receipt.md containing exactly LOCAL_OK followed by a newline. Return a short acknowledgement.",
            |message|message.starts_with("允许 Codex") || (message.contains("receipt.md")&&message.ends_with("LOCAL_OK\n")),
            ||true
        )?;
        assert_eq!(TaskTree::latest_codex(&state)?, result);
        println!(
            "native={} reviewed={}",
            result.contains("工作树当前状态"),
            result.contains("桌面写入了")
        );
        assert_eq!(
            fs::read_to_string(model.path().join("receipt.md"))?.trim(),
            "LOCAL_OK"
        );
        assert!(!repo.join("receipt.md").exists());
        println!("verified checkout, session, receipt and original");
        return Ok(());
    }
    for bad in [
        "../demo.rs",
        ".git/config",
        "src/CON.txt",
        "src/token.txt",
        "src/./demo.rs",
        "src/test.md:stream",
    ] {
        assert!(
            t.edit(&state, bad, "add", "demo", |_| panic!(), || true)
                .is_err()
        );
    }
    assert!(
        t.edit(
            &state,
            "src/demo.rs",
            "replace",
            "next",
            |_| {
                fs::write(&path, "changed").unwrap();
                true
            },
            || true
        )
        .is_err()
    );
    assert_eq!(fs::read_to_string(&path)?, "changed");
    t.edit(&state, "src/demo.rs", "replace", "next", |_| true, || true)?;
    t.edit(&state, "src/new.py", "add", "pass", |_| true, || true)?;
    assert!(
        t.edit(&state, "src/new.py", "add", "again", |_| panic!(), || true)
            .is_err()
    );
    t.edit(&state, "src/new.py", "remove", "", |_| true, || true)?;
    assert!(!t.root.join("src/new.py").exists());
    assert_eq!(fs::read_to_string(&path)?, "next");
    assert_eq!(fs::read_to_string(repo.join("src/demo.rs"))?, "before");
    assert_eq!(git(&repo, &["status", "--porcelain"])?, "");
    let db = control(&state)?;
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM local_tree_log WHERE verified=1",
            [],
            |row| row.get::<_, i64>(0)
        )?,
        4
    );
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM local_tree_log WHERE verified=0",
            [],
            |row| row.get::<_, i64>(0)
        )?,
        1
    );
    assert!(private(".wumode-held-test"));
    assert!(private(".witchup-held-test"));
    let another = || TaskTree::prepare(&state, &repo, &parent, |_| true, || true);
    let clean = another()?;
    let root = clean.root.clone();
    assert!(clean.remove(&state, |_| true, || true)?);
    assert!(!root.exists());
    let dirty = another()?;
    let root = dirty.root.clone();
    fs::write(root.join("extra.md"), "keep")?;
    assert!(!dirty.remove(&state, |m| !m.contains("永久丢失"), || true)?);
    assert!(root.join("extra.md").exists());
    let busy = another()?;
    let held = File::options()
        .read(true)
        .share_mode(0)
        .open(busy.root.join("src/demo.rs"))?;
    assert!(busy.remove(&state, |_| panic!(), || true).is_err());
    drop(held);
    let force = another()?;
    fs::write(force.root.join("extra.md"), "test")?;
    assert!(force.remove(&state, |_| true, || true)?);
    let deps = another()?;
    assert!(deps.install(|_| panic!(), || true)?.contains("手动"));
    fs::write(deps.root.join("package-lock.json"), "{}")?;
    let response = deps.install(|_| false, || true)?;
    assert!(response.contains("取消") || response.contains("缺少"));
    if crate::names::env_var_os("WUMODE_TEST_OFFLINE_INSTALL", "WITCHUP_TEST_OFFLINE_INSTALL").is_some() {
        fs::write(
            deps.root.join("package.json"),
            r#"{"name":"fixture","version":"1.0.0"}"#,
        )?;
        fs::write(
            deps.root.join("package-lock.json"),
            r#"{"name":"fixture","lockfileVersion":3,"packages":{"":{"name":"fixture","version":"1.0.0"}}}"#,
        )?;
        let result = deps.install(|_| true, || true)?;
        println!("{result}");
        assert!(result.ends_with("退出码 0"));
        let py = another()?;
        fs::write(py.root.join("requirements.txt"), "# no packages")?;
        let result = py.install(|_| true, || true)?;
        println!("{result}");
        assert!(result.ends_with("退出码 0"));
    }
    t.until = Instant::now();
    assert!(
        t.edit(&state, "src/demo.rs", "remove", "", |_| panic!(), || true)
            .is_err()
    );
    Ok(())
}
