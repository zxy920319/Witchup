use super::*;
use std::os::windows::process::CommandExt;
use std::process::Stdio;

fn inventory(path: &Path, entries: &mut Vec<(PathBuf, u64, u64)>, depth: u32) -> Result<()> {
    if depth > 80 {
        return Err("deep checkout".into());
    }
    for item in fs::read_dir(path)? {
        let child = item?.path();
        let m = fs::symlink_metadata(&child)?;
        if m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 || entries.len() >= 200000 {
            return Err("unsupported checkout".into());
        }
        // An exclusive delete-capable open detects occupied files before Git starts.
        let _probe = File::options()
            .access_mode(DELETE | FILE_READ_ATTRIBUTES)
            .share_mode(0)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(&child)?;
        drop(_probe);
        entries.push((child.clone(), m.len(), m.last_write_time()));
        if m.is_dir() {
            inventory(&child, entries, depth + 1)?;
        }
    }
    Ok(())
}
impl TaskTree {
    pub fn codex(
        &self,
        state: &Path,
        prompt: &str,
        confirm: impl Fn(&str) -> bool,
        live: impl Fn() -> bool,
    ) -> Result<String> {
        self.check(&live)?;
        let valid = || live() && Instant::now() < self.until;
        if !confirm(&format!(
            "允许 Codex 使用原生登录在独立工作树内执行命令、修改文件？\n{}\n{}\n会向模型发送任务及相关代码，可能消耗额度。仅限可信仓库。\n{}",
            self.root.display(),
            self.branch,
            prompt
        )) {
            return Ok("已取消调用".into());
        }
        self.check(&valid)?;
        let record = intent(
            state,
            &self.branch,
            "codex_start",
            serde_json::json!([self.root, prompt]),
        )?;
        let initially_clean = git(&self.root, &["status", "--porcelain"])?.is_empty();
        let (session, answer) = crate::tools::harness::edit_checkout(
            &self.root,
            prompt,
            |launch| record_launch(&record, launch),
            valid,
        )?;
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Draft {
            new_file: String,
            text: String,
        }
        let mut mode = "工作树当前状态（含已有变更）";
        if initially_clean
            && git(&self.root, &["status", "--porcelain"])?.is_empty()
            && let Ok(draft) = serde_json::from_str::<Draft>(&answer)
            && draft.text.len() <= 1600
            && !draft.text.contains('\0')
        {
            mode = "模型仅提供建议，桌面写入未确认，请核对文件";
            if self
                .edit(
                    state,
                    &draft.new_file,
                    "add",
                    &draft.text,
                    |info| {
                        confirm(&format!(
                            "Codex 未直接写入。请审阅以下新增文件提案。\n{info}\n\n{}",
                            draft.text
                        ))
                    },
                    valid,
                )
                .is_ok()
            {
                mode = "已确认，桌面写入了 Codex 的新增文件提案";
            }
        }
        let changes = git(&self.root, &["status", "--short", "--untracked-files=all"])?;
        let summary = if changes.is_empty() {
            "未发现 Git 变更".to_string()
        } else {
            changes.lines().take(100).collect::<Vec<_>>().join("\n")
        };
        let diff = if changes.is_empty() {
            String::new()
        } else {
            git(
                &self.root,
                &["diff", "--no-ext-diff", "--no-textconv", "--stat", "HEAD"],
            )
            .unwrap_or_default()
        };
        let message = format!(
            "Session {session}\n{}\n{mode}\n{summary}\n{}\n\n{answer}",
            self.root.display(),
            diff.chars().take(4000).collect::<String>()
        );
        verified(intent(
            state,
            &self.branch,
            "codex_result",
            serde_json::json!(message),
        )?)?;
        verified(record)?;
        Ok(message)
    }

    pub fn dsh(
        &self,
        state: &Path,
        prompt: &str,
        confirm: impl Fn(&str) -> bool,
        live: impl Fn() -> bool,
    ) -> Result<String> {
        self.check(&live)?;
        let valid = || live() && Instant::now() < self.until;
        if !confirm(&format!(
            "允许 DeepSeek Harness 使用本机已登录的 DSH 账号在独立工作树内执行命令、修改文件？\n{}\n{}\n会向 DeepSeek 发送任务及相关代码，可能消耗账号额度。仅限可信仓库。\n{}",
            self.root.display(),
            self.branch,
            prompt
        )) {
            return Ok("已取消调用".into());
        }
        self.check(&valid)?;
        let record = intent(
            state,
            &self.branch,
            "dsh_start",
            serde_json::json!([self.root, prompt]),
        )?;
        let (session, answer) = crate::tools::harness::dsh_edit_checkout(
            &self.root,
            prompt,
            |launch| record_launch(&record, launch),
            valid,
        )?;
        let changes = git(&self.root, &["status", "--short", "--untracked-files=all"])?;
        let summary = if changes.is_empty() {
            "未发现 Git 变更".to_string()
        } else {
            changes.lines().take(100).collect::<Vec<_>>().join("\n")
        };
        let diff = if changes.is_empty() {
            String::new()
        } else {
            git(
                &self.root,
                &["diff", "--no-ext-diff", "--no-textconv", "--stat", "HEAD"],
            )
            .unwrap_or_default()
        };
        let message = format!(
            "Session {session}\n{}\n{}\n{}\n\n{answer}",
            self.root.display(),
            summary,
            diff.chars().take(4000).collect::<String>()
        );
        verified(intent(
            state,
            &self.branch,
            "dsh_result",
            serde_json::json!(message),
        )?)?;
        verified(record)?;
        Ok(message)
    }

    pub fn agy(
        &self,
        state: &Path,
        prompt: &str,
        confirm: impl Fn(&str) -> bool,
        live: impl Fn() -> bool,
    ) -> Result<String> {
        self.check(&live)?;
        let valid = || live() && Instant::now() < self.until;
        if !confirm(&format!(
            "允许 Antigravity 使用本机已登录账号在独立工作树内执行命令、修改文件？\n{}\n{}\n会向 Google 发送任务及相关代码，可能消耗账号额度。仅限可信仓库。\n{}",
            self.root.display(),
            self.branch,
            prompt
        )) {
            return Ok("已取消调用".into());
        }
        self.check(&valid)?;
        let record = intent(
            state,
            &self.branch,
            "agy_start",
            serde_json::json!([self.root, prompt]),
        )?;
        let (session, answer) = crate::tools::harness::agy_edit_checkout(
            &self.root,
            prompt,
            |launch| record_launch(&record, launch),
            valid,
        )?;
        let changes = git(&self.root, &["status", "--short", "--untracked-files=all"])?;
        let summary = if changes.is_empty() {
            "未发现 Git 变更".to_string()
        } else {
            changes.lines().take(100).collect::<Vec<_>>().join("\n")
        };
        let diff = if changes.is_empty() {
            String::new()
        } else {
            git(
                &self.root,
                &["diff", "--no-ext-diff", "--no-textconv", "--stat", "HEAD"],
            )
            .unwrap_or_default()
        };
        let message = format!(
            "Session {session}\n{}\n{}\n{}\n\n{answer}",
            self.root.display(),
            summary,
            diff.chars().take(4000).collect::<String>()
        );
        verified(intent(
            state,
            &self.branch,
            "agy_result",
            serde_json::json!(message),
        )?)?;
        verified(record)?;
        Ok(message)
    }

    pub fn grok(
        &self,
        state: &Path,
        prompt: &str,
        confirm: impl Fn(&str) -> bool,
        live: impl Fn() -> bool,
    ) -> Result<String> {
        self.check(&live)?;
        let valid = || live() && Instant::now() < self.until;
        if !confirm(&format!(
            "允许 Grok 使用本机已登录账号在独立工作树内执行命令、修改文件？\n{}\n{}\n会向 xAI 发送任务及相关代码，可能消耗账号额度。仅限可信仓库。\n{}",
            self.root.display(),
            self.branch,
            prompt
        )) {
            return Ok("已取消调用".into());
        }
        self.check(&valid)?;
        let record = intent(
            state,
            &self.branch,
            "grok_start",
            serde_json::json!([self.root, prompt]),
        )?;
        let (session, answer) = crate::tools::harness::grok_edit_checkout(
            &self.root,
            prompt,
            |launch| record_launch(&record, launch),
            valid,
        )?;
        let changes = git(&self.root, &["status", "--short", "--untracked-files=all"])?;
        let summary = if changes.is_empty() {
            "未发现 Git 变更".to_string()
        } else {
            changes.lines().take(100).collect::<Vec<_>>().join("\n")
        };
        let diff = if changes.is_empty() {
            String::new()
        } else {
            git(
                &self.root,
                &["diff", "--no-ext-diff", "--no-textconv", "--stat", "HEAD"],
            )
            .unwrap_or_default()
        };
        let message = format!(
            "Session {session}\n{}\n{}\n{}\n\n{answer}",
            self.root.display(),
            summary,
            diff.chars().take(4000).collect::<String>()
        );
        verified(intent(
            state,
            &self.branch,
            "grok_result",
            serde_json::json!(message),
        )?)?;
        verified(record)?;
        Ok(message)
    }

    pub fn codebuddy(
        &self,
        state: &Path,
        prompt: &str,
        confirm: impl Fn(&str) -> bool,
        live: impl Fn() -> bool,
    ) -> Result<String> {
        self.check(&live)?;
        let valid = || live() && Instant::now() < self.until;
        if !confirm(&format!(
            "允许 CodeBuddy 使用本机已登录账号在独立工作树内执行命令、修改文件？\n{}\n{}\n会向腾讯发送任务及相关代码，可能消耗账号额度。仅限可信仓库。\n{}",
            self.root.display(),
            self.branch,
            prompt
        )) {
            return Ok("已取消调用".into());
        }
        self.check(&valid)?;
        let record = intent(
            state,
            &self.branch,
            "codebuddy_start",
            serde_json::json!([self.root, prompt]),
        )?;
        let (session, answer) = crate::tools::harness::codebuddy_edit_checkout(
            &self.root,
            prompt,
            |launch| record_launch(&record, launch),
            valid,
        )?;
        let changes = git(&self.root, &["status", "--short", "--untracked-files=all"])?;
        let summary = if changes.is_empty() {
            "未发现 Git 变更".to_string()
        } else {
            changes.lines().take(100).collect::<Vec<_>>().join("\n")
        };
        let diff = if changes.is_empty() {
            String::new()
        } else {
            git(
                &self.root,
                &["diff", "--no-ext-diff", "--no-textconv", "--stat", "HEAD"],
            )
            .unwrap_or_default()
        };
        let message = format!(
            "Session {session}\n{}\n{}\n{}\n\n{answer}",
            self.root.display(),
            summary,
            diff.chars().take(4000).collect::<String>()
        );
        verified(intent(
            state,
            &self.branch,
            "codebuddy_result",
            serde_json::json!(message),
        )?)?;
        verified(record)?;
        Ok(message)
    }

    pub fn latest_codex(state: &Path) -> Result<String> {
        let db = control(state)?;
        let (key,sealed):(String,Vec<u8>)=db.query_row("SELECT task,sealed FROM local_tree_log WHERE action IN ('codex_result','dsh_result','agy_result','grok_result','codebuddy_result') AND verified=1 ORDER BY id DESC LIMIT 1",[],|row|Ok((row.get(0)?,row.get(1)?)))?;
        Ok(serde_json::from_slice(&local_data(
            Sha256::digest(key).into(),
            &sealed,
            false,
        )?)?)
    }
    fn preview_removal(&self, live: &impl Fn() -> bool) -> Result<(String, [u8; 32])> {
        self.check(live)?;
        let name = self.root.file_name().ok_or("no name")?;
        let admin = self.repo.join(".git/worktrees").join(name);
        let _pins = local_directory(&admin)?;
        if admin.join("locked").try_exists()?
            || admin.join("index.lock").try_exists()?
            || self
                .marker
                .trim_end()
                .strip_prefix("gitdir: ")
                .map(Path::new)
                != Some(admin.as_path())
        {
            return Err("unavailable checkout".into());
        }
        let status = git(
            &self.root,
            &[
                "status",
                "--porcelain=v1",
                "--ignored",
                "--untracked-files=all",
            ],
        )?;
        let mut files = Vec::new();
        inventory(&self.root, &mut files, 0)?;
        files.sort();
        Ok((status, Sha256::digest(serde_json::to_vec(&files)?).into()))
    }
    pub fn remove(
        mut self,
        state: &Path,
        confirm: impl Fn(&str) -> bool,
        live: impl Fn() -> bool,
    ) -> Result<bool> {
        use crate::worktrees::patrol::review;
        review::guard(state, &self.root)?;
        let snapshot = self.preview_removal(&live)?;
        let force = !snapshot.0.is_empty();
        let deadline = Instant::now() + Duration::from_secs(120);
        let path = self.root.to_str().ok_or("path")?;
        if !confirm(&format!(
            "移除本次独立工作树及其中的文件？\n{path}\n保留分支 {}。请确认已经停止使用。",
            self.branch
        )) {
            return Ok(false);
        }
        if force
            && (!live()
                || !confirm(&format!(
                    "以下未提交、未跟踪或忽略的文件将永久丢失。确认强制移除？\n共 {} 项，最多展示前 10 项\n{}",
                    snapshot.0.lines().count(),
                    snapshot.0.lines().take(10).collect::<Vec<_>>().join("\n")
                )))
        {
            return Ok(false);
        }
        let record = intent(
            state,
            &self.branch,
            "remove_tree",
            serde_json::json!([path, self.head]),
        )?;
        if self.preview_removal(&live)? != snapshot || !live() || Instant::now() >= deadline {
            return Err("changed".into());
        }
        let _guard = review::MUTATION
            .lock()
            .map_err(|_| "protection unavailable")?;
        review::guard(state, &self.root)?;
        self._pins.pop();
        let mut args = vec!["worktree", "remove"];
        if force {
            args.push("--force")
        }
        args.extend(["--", path]);
        git(&self.repo, &args)?;
        if self.root.try_exists()?
            || git(
                &self.repo,
                &["rev-parse", &format!("refs/heads/{}", self.branch)],
            )? != self.head
        {
            return Err("unconfirmed".into());
        }
        verified(record)?;
        Ok(true)
    }

    pub fn install(
        &self,
        confirm: impl Fn(&str) -> bool,
        live: impl Fn() -> bool,
    ) -> Result<String> {
        self.check(&live)?;
        let home = crate::tools::package::profile()?;
        let node = PathBuf::from(r"C:\Program Files\nodejs\node.exe");
        let uv = home.join(r".local\bin\uv.exe");
        let has = |file: &str| self.root.join(file).is_file();
        let (program, lock, args, label) = if has("pnpm-lock.yaml") {
            (
                home.join(r"AppData\Local\pnpm\bin\pnpm.cmd"),
                "pnpm-lock.yaml",
                vec!["install", "--frozen-lockfile"],
                "pnpm install --frozen-lockfile",
            )
        } else if has("yarn.lock") {
            let flag = if has(".yarnrc.yml") {
                "--immutable"
            } else {
                "--frozen-lockfile"
            };
            (
                node.with_file_name("yarn.cmd"),
                "yarn.lock",
                vec!["install", flag],
                "yarn install（冻结锁文件）",
            )
        } else if has("package-lock.json") {
            (
                node,
                "package-lock.json",
                vec![
                    r"C:\Program Files\nodejs\node_modules\npm\bin\npm-cli.js",
                    "ci",
                    "--no-audit",
                    "--no-fund",
                ],
                "npm ci",
            )
        } else if has("uv.lock") {
            (uv, "uv.lock", vec!["sync", "--frozen"], "uv sync --frozen")
        } else if has("requirements.txt") {
            (
                uv,
                "requirements.txt",
                vec![
                    "pip",
                    "install",
                    "--python",
                    r".venv\Scripts\python.exe",
                    "-r",
                    "requirements.txt",
                ],
                "uv venv + uv pip install -r requirements.txt",
            )
        } else {
            return Ok("没有支持的锁文件，请手动准备环境".into());
        };
        let _lock = open(&self.root.join(lock), false)?;
        if !program.is_file() {
            return Ok(format!("缺少对应工具，请手动执行 {label}"));
        }
        let _tool = open(&program, false)?;
        if !confirm(&format!(
            "允许在可信工作树中执行 {label}？\n{}\n工具 {}\n可能联网下载、运行项目安装脚本并重建依赖。仅在信任此仓库时继续。",
            self.root.display(),
            program.display()
        )) {
            return Ok("已取消安装".into());
        }
        let run = |args: &[&str]| -> Result<i32> {
            self.check(&live)?;
            let mut cmd = Command::new(&program);
            cmd.current_dir(&self.root)
                .env_clear()
                .args(args)
                .creation_flags(0x08000000)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            for key in [
                "SYSTEMROOT",
                "WINDIR",
                "COMSPEC",
                "TEMP",
                "TMP",
                "USERPROFILE",
                "LOCALAPPDATA",
                "APPDATA",
                "PATH",
                "PROGRAMDATA",
                "PROGRAMFILES",
            ] {
                if let Some(value) = std::env::var_os(key) {
                    cmd.env(key, value);
                }
            }
            cmd.env("CI", "1").env("UV_PYTHON_DOWNLOADS", "never");
            #[cfg(test)]
            cmd.env("npm_config_offline", "true")
                .env("UV_OFFLINE", "1")
                .env("npm_config_cache", self.root.join(".cache"))
                .env("UV_CACHE_DIR", self.root.join(".uv-cache"));
            let mut child = cmd.spawn()?;
            loop {
                if let Some(exit) = child.try_wait()? {
                    return exit.code().ok_or_else(|| "aborted".into());
                }
                if !live() || Instant::now() >= self.until {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err("interrupted".into());
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        };
        if lock == "requirements.txt" {
            if !self.root.join(".venv").try_exists()? && run(&["venv", ".venv"])? != 0 {
                return Ok("创建虚拟环境失败，可重试".into());
            }
            let _pins = local_directory(&self.root.join(r".venv\Scripts"))?;
            let _python = open(&self.root.join(r".venv\Scripts\python.exe"), false)?;
            return Ok(format!("{label} · 退出码 {}", run(&args)?));
        }
        Ok(format!("{label} · 退出码 {}", run(&args)?))
    }
}

// Tie the suspended process to the exact pending operation before releasing it.
// A failed write aborts launch. A stale PID alone is never authority to cancel.
fn record_launch((db, id): &(Connection, i64), launch: wumode_file_worker::Launch) -> Result<()> {
    if launch.pid == 0 || launch.created == 0 {
        return Err("invalid process receipt".into());
    }
    db.execute_batch("CREATE TABLE IF NOT EXISTS local_tree_launch(intent_id INTEGER PRIMARY KEY REFERENCES local_tree_log(id), pid INTEGER NOT NULL, created INTEGER NOT NULL)")?;
    if db.execute(
        "INSERT INTO local_tree_launch SELECT id,?,? FROM local_tree_log WHERE id=? AND verified=0",
        params![launch.pid, launch.created, id],
    )? != 1
    {
        return Err("missing launch intent".into());
    }
    Ok(())
}
#[test]
fn launch_receipt_requires_pending_intent() -> Result<()> {
    let db = Connection::open_in_memory()?;
    db.execute_batch("CREATE TABLE local_tree_log(id INTEGER PRIMARY KEY,verified INTEGER); INSERT INTO local_tree_log VALUES(1,0),(2,1)")?;
    let record = (db, 1);
    let launch = wumode_file_worker::Launch {
        pid: 42,
        created: 12345,
    };
    record_launch(&record, launch)?;
    assert!(record_launch(&record, launch).is_err());
    let saved: (u32, u64) = record.0.query_row(
        "SELECT pid,created FROM local_tree_launch WHERE intent_id=1",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    assert_eq!(saved, (42, 12345));
    assert!(record_launch(&(record.0, 2), launch).is_err());
    Ok(())
}
