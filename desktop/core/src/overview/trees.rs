//! A read-only view over saved project roots and the existing Workspace review.
//! No fetch, filesystem crawl, deletion eligibility, or caller-supplied path.
use crate::{saved, scan, worktrees::patrol::review};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashSet},
    fs::{self, File},
    io::Read,
    os::windows::process::CommandExt,
    path::{Component, Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const GIT: &str = r"C:\Program Files\Git\cmd\git.exe";
const LIMIT: usize = 1 << 20;
const MAX_TREES: usize = 150;
const MAX_EVENTS: usize = 600;

fn display(path: &Path) -> String {
    path.to_string_lossy()
        .trim_start_matches(r"\\?\")
        .replace('/', "\\")
}
fn normal(path: &Path) -> PathBuf {
    PathBuf::from(display(path).to_lowercase())
}

fn allowed(path: &Path, roots: &[PathBuf]) -> bool {
    path.is_absolute()
        && !path.components().any(|c| match c {
            Component::ParentDir => true,
            Component::Normal(n) => scan::private(&n.to_string_lossy()),
            _ => false,
        })
        && roots.iter().any(|root| normal(path).starts_with(root))
}

fn digest(s: &str) -> String {
    format!("{:x}", Sha256::digest(s.as_bytes()))
}

// No implicit config, prompt, credentials, hooks, external diff, submodule
// inspection, index refresh, or network access. Drain concurrently so a large
// status cannot hold the process alive while the deadline elapses.
fn git(dir: &Path, args: &[&str], until: Instant) -> Option<String> {
    let end = until.min(Instant::now() + Duration::from_secs(3));
    if Instant::now() >= end {
        return None;
    }
    let mut cmd = Command::new(GIT);
    cmd.env_clear();
    for name in ["SystemRoot", "WINDIR", "TMP", "TEMP"] {
        if let Some(v) = std::env::var_os(name) {
            cmd.env(name, v);
        }
    }
    let mut child = cmd
        .current_dir(dir)
        .creation_flags(0x08000000)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "NUL")
        .env("GIT_ALLOW_PROTOCOL", "")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_NO_LAZY_FETCH", "1")
        .args([
            "--no-optional-locks",
            "--no-replace-objects",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.untrackedCache=false",
            "-c",
            "core.hooksPath=NUL",
            "-c",
            "core.quotePath=false",
            "-c",
            "log.showSignature=false",
        ])
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .ok()?;
    let pipe = child.stdout.take()?;
    let reader = thread::spawn(move || {
        let mut bytes = Vec::new();
        pipe.take(LIMIT as u64 + 1).read_to_end(&mut bytes).ok()?;
        (bytes.len() <= LIMIT).then_some(bytes)
    });
    let ok = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s.success(),
            Ok(None) if Instant::now() < end => thread::sleep(Duration::from_millis(8)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break false;
            }
        }
    };
    if !ok {
        return None;
    }
    String::from_utf8(reader.join().ok()??).ok()
}

fn github(url: &str) -> Option<String> {
    let name = [
        "https://github.com/",
        "git@github.com:",
        "ssh://git@github.com/",
    ]
    .iter()
    .find_map(|s| url.strip_prefix(s))?;
    let name = name.strip_suffix(".git").unwrap_or(name);
    crate::review::PullRequest::parse(&format!("https://github.com/{name}/pull/1")).ok()?;
    Some(name.to_string())
}

fn field<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    s.split('\0').find_map(|p| p.strip_prefix(prefix))
}
fn oid(s: &str) -> bool {
    matches!(s.len(), 40 | 64) && s.bytes().all(|c| c.is_ascii_hexdigit())
}

fn status(s: &str, item: &mut Value) {
    let mut changed = 0;
    let mut untracked = 0;
    let mut conflicts = 0;
    for line in s.split_terminator('\0') {
        match line.as_bytes().first() {
            Some(b'1' | b'2') => changed += 1,
            Some(b'?') => untracked += 1,
            Some(b'u') => conflicts += 1,
            _ => {}
        }
    }
    item["changed"] = json!(changed);
    item["untracked"] = json!(untracked);
    item["conflicts"] = json!(conflicts);
    if let Some(upstream) = field(s, "# branch.upstream ") {
        item["upstream"] = json!(upstream);
        if let Some((a, b)) = field(s, "# branch.ab +").and_then(|v| v.split_once(" -"))
            && let (Ok(a), Ok(b)) = (a.parse::<u64>(), b.parse::<u64>())
        {
            item["ahead"] = json!(a);
            item["behind"] = json!(b);
        }
    }
}

// Git must not resolve an arbitrary .git file into an unrelated directory.
// Pin both sides and require reciprocal pointers under the approved common dir.
fn line(p: &Path) -> Option<(File, String)> {
    let mut file = scan::open(p, false).ok()?;
    if scan::links(&file).ok()? != 1 || file.metadata().ok()?.len() > 4096 {
        return None;
    }
    let mut s = String::new();
    file.read_to_string(&mut s).ok()?;
    (s.lines().count() == 1).then(|| (file, s.trim_end().to_owned()))
}
fn linked(path: &Path, repo: &Path) -> Option<Vec<File>> {
    let mut pins = scan::local_directory(path).ok()?;
    if normal(path) == normal(repo) {
        return Some(pins);
    }
    let (dot, pointer) = line(&path.join(".git"))?;
    let link = Path::new(pointer.strip_prefix("gitdir: ")?);
    if normal(link.parent()?) != normal(&repo.join(".git/worktrees")) {
        return None;
    }
    pins.extend(scan::local_directory(link).ok()?);
    let (common, rel) = line(&link.join("commondir"))?;
    let (back, file) = line(&link.join("gitdir"))?;
    if rel != "../.." || normal(Path::new(&file)) != normal(&path.join(".git")) {
        return None;
    }
    pins.extend([dot, common, back]);
    Some(pins)
}

#[derive(Default)]
struct View {
    items: Vec<Value>,
    events: Vec<Value>,
    seen: HashSet<String>,
    partial: bool,
    outside: usize,
}

impl View {
    fn history(&mut self, repo: &Path, item: &mut Value, until: Instant) {
        let Some(head) = item["head"].as_str().filter(|v| oid(v)).map(str::to_owned) else {
            return;
        };
        let Some(raw) = git(
            repo,
            &[
                "log",
                "--no-show-signature",
                "--since=31.days.ago",
                "--max-count=101",
                "--format=%H%x00%ct%x00%s",
                &head,
                "--",
            ],
            until,
        ) else {
            self.partial = true;
            return;
        };
        for (i, line) in raw.lines().enumerate() {
            if i >= 100 || self.events.len() >= MAX_EVENTS {
                self.partial = true;
                break;
            }
            let mut fields = line.splitn(3, '\0');
            let Some(sha) = fields.next().filter(|v| oid(v)) else {
                continue;
            };
            let Some(time) = fields.next().and_then(|v| v.parse::<u64>().ok()) else {
                continue;
            };
            let title = fields
                .next()
                .unwrap_or("")
                .chars()
                .filter(|c| !c.is_control())
                .take(140)
                .collect::<String>();
            if i == 0 && sha == head {
                item["time"] = json!(time);
                item["title"] = json!(title);
            }
            let id = format!("git:{}:{sha}", item["repoId"].as_str().unwrap_or_default());
            if self.seen.insert(id.clone()) {
                self.events.push(
                    json!({"id":id,"time":time,"project":item["project"],"title":title,
                    "actor":"未知","device":"本机","commit":item["github"].is_string().then_some(sha),
                    "detail":format!("Git · {}",&sha[..8]),"ref":item["id"]}),
                );
            }
        }
    }
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or("")
}
fn branch_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 255
        && !s.contains("..")
        && s.chars().all(|c| c.is_alphanumeric() || "-_./".contains(c))
}

struct Source<'a> {
    roots: &'a [PathBuf],
    rows: &'a [Value],
    observed: Option<u64>,
    until: Instant,
}

impl Source<'_> {
    fn repo(&self, repo: &Path, view: &mut View) -> Option<()> {
        let _dir = scan::local_directory(&repo.join(".git")).ok()?;
        let config = repo.join(".git").join("config");
        let _config = scan::open(&config, false).ok()?;
        if scan::links(&_config).ok()? != 1 {
            return None;
        }
        let settings = git(
            repo,
            &["config", "--local", "--no-includes", "--null", "--list"],
            self.until,
        )?;
        let mut origin = None;
        let mut target = None;
        for entry in settings.split_terminator('\0') {
            let (key, value) = entry.split_once('\n').unwrap_or((entry, ""));
            let key = key.to_ascii_lowercase();
            if [
                "include.",
                "includeif.",
                "filter.",
                "core.worktree",
                "extensions.",
                "core.sparsecheckout",
                "core.attributesfile",
                "core.excludesfile",
                "core.alternaterefscommand",
            ]
            .iter()
            .any(|k| key.starts_with(k))
            {
                return None;
            }
            if key == "remote.origin.url" && origin.replace(value).is_some() {
                return None;
            }
            if key == "gitflow.branch.develop" && target.replace(value.to_owned()).is_some() {
                return None;
            }
        }
        let github = origin.and_then(github);
        let project = github.clone().unwrap_or_else(|| {
            repo.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string()
        });
        let repo_id = digest(&normal(repo).to_string_lossy());
        let registered = git(repo, &["worktree", "list", "--porcelain", "-z"], self.until)?;
        if target.is_none() {
            target = git(
                repo,
                &["symbolic-ref", "-q", "refs/remotes/origin/HEAD"],
                self.until,
            )
            .and_then(|v| {
                v.trim()
                    .strip_prefix("refs/remotes/origin/")
                    .map(str::to_owned)
            });
        }
        let mut seen = HashSet::new();
        for entry in registered.split("\0\0").filter(|s| !s.is_empty()) {
            if view.items.len() >= MAX_TREES || Instant::now() >= self.until {
                view.partial = true;
                break;
            }
            let Some(raw) = field(entry, "worktree ") else {
                view.partial = true;
                continue;
            };
            let path = PathBuf::from(display(Path::new(raw)));
            if !allowed(&path, self.roots) {
                view.outside += 1;
                continue;
            }
            let norm = normal(&path);
            if !seen.insert(norm.clone()) {
                continue;
            }
            let head = field(entry, "HEAD ").unwrap_or("");
            let branch = field(entry, "branch ").and_then(|v| v.strip_prefix("refs/heads/"));
            let prior = self.rows.iter().find(|r| {
                r["kind"].is_null()
                    && normal(Path::new(text(&r["repo"]))) == normal(repo)
                    && normal(Path::new(text(&r["path"]))) == norm
            });
            let mut item = json!({"id":digest(&format!("{repo_id}:{}",norm.display())),
                "repo":display(repo),"repoId":repo_id,"path":display(&path),"main":norm==normal(repo),
                "project":project,"github":github,"head":head,"branch":branch,"locked":field(entry,"locked").is_some(),
                "prunable":field(entry,"prunable").is_some(),"aliases": [raw]});
            let mut integration = target.as_deref();
            if let Some(row) = prior {
                item["reviewed"] = json!(true);
                if text(&row["head"]) == head && branch == row["branch"].as_str() {
                    item["active"] = row["active"].clone();
                    item["observed"] = json!(self.observed);
                    if text(&row["path"]) != raw {
                        item["aliases"] = json!([raw, row["path"]])
                    }
                    if integration.is_none()
                        && !matches!(text(&row["target"]), "" | "未核验" | "未确定")
                    {
                        integration = row["target"].as_str();
                    }
                }
            }
            if let Some(pins) = linked(&path, repo) {
                let info = git(
                    &path,
                    &[
                        "status",
                        "--branch",
                        "--porcelain=v2",
                        "--no-renames",
                        "-z",
                        "--ignore-submodules=all",
                        "--untracked-files=normal",
                        "--",
                        ".",
                        ":(exclude,glob,icase)**/.codex*/**",
                        ":(exclude,glob,icase)**/.claude/**",
                        ":(exclude,glob,icase)**/.cursor/**",
                        ":(exclude,glob,icase)**/.gemini/**",
                        ":(exclude,glob,icase)**/.opencode/**",
                        ":(exclude,glob,icase)**/.copilot/**",
                        ":(exclude,glob,icase)**/.grok/**",
                        ":(exclude,glob,icase)**/.antigravity/**",
                        ":(exclude,glob,icase)**/.codebuddy/**",
                        ":(exclude,glob,icase)**/.wumode/**",
                        ":(exclude,glob,icase)**/.witchup/**",
                        ":(exclude,glob,icase)**/.dsh*/**",
                        ":(exclude,glob,icase)**/sessions/**",
                        ":(exclude,glob,icase)**/archived_sessions/**",
                        ":(exclude,glob,icase)**/.ssh/**",
                        ":(exclude,glob,icase)**/.aws/**",
                        ":(exclude,glob,icase)**/.env*",
                    ],
                    self.until,
                );
                if let Some(s) = info.filter(|s| {
                    field(s, "# branch.oid ") == Some(head)
                        && field(s, "# branch.head ") == Some(branch.unwrap_or("(detached)"))
                }) {
                    status(&s, &mut item);
                    // This is positive evidence only. A missing executable
                    // match never proves that the checkout is idle.
                    if let Ok(Some(reason)) = crate::processes::checkout_busy(&path) {
                        item["busy"] = json!(reason);
                    }
                    if let Some(target) = integration.filter(|v| branch_name(v)) {
                        item["target"] = json!(target);
                        if let Some(v) = git(
                            repo,
                            &[
                                "rev-list",
                                "--max-count=1",
                                head,
                                "--not",
                                &format!("refs/heads/{target}"),
                                "--",
                            ],
                            self.until,
                        ) {
                            item["contained"] = json!(v.is_empty());
                        }
                    }
                    view.history(repo, &mut item, self.until);
                } else {
                    item["error"] = json!("状态不可读或检出已变化");
                }
                drop(pins);
            } else {
                item["error"] = json!(match fs::symlink_metadata(&path) {
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => "目录缺失",
                    Err(_) => "目录不可访问",
                    Ok(_) => "Git 登记不匹配或目录不可核验",
                });
            }
            view.partial |= item["error"].is_string();
            view.items.push(item);
        }
        Some(())
    }
}

// Reuse the last approved cache inventory. This must not run patrol(), which
// may send a notification or remove caches when cleanup has been enabled.
pub(super) fn budget_alerts(dir: &Path, now: u64) -> crate::Result<Vec<Value>> {
    let mut roots = vec![];
    let mut grants = vec![];
    for choice in saved::list(dir)? {
        let mut path = PathBuf::new();
        if let Ok(grant) = saved::authorize(dir, choice.id, false, |p| {
            path = p.into();
            true
        }) && allowed(&path, &[normal(&path)])
        {
            roots.push(normal(&path));
            grants.push((choice.id, grant));
        }
    }
    if roots.is_empty() {
        return Ok(vec![]);
    }
    let mut panel = review::panel(dir)?;
    let Some(at) = panel["summary"]["time"]
        .as_u64()
        .filter(|t| *t <= now && now - *t < 3600)
    else {
        return Ok(vec![]);
    };
    let valid = |r: &Value| allowed(Path::new(text(&r["repo"])), &roots);
    panel["items"]
        .as_array_mut()
        .ok_or("missing rows")?
        .retain(valid);
    let alerts=review::workspace::budget::summary(dir,&panel)?.into_iter()
        .filter(|r|r["alert"]==true && r["present"]==true && r["limits"]["automatic"]==false && valid(r))
        .map(|r|json!({"project":Path::new(text(&r["repo"])).file_name().unwrap_or_default().to_string_lossy(),
            "ref":r["id"],"expiry":at+3600,"time":at})).collect();
    for (id, _) in grants {
        saved::authorize(dir, id, false, |_| true)?;
    }
    Ok(alerts)
}

pub fn query(dir: &Path) -> Result<Value, String> {
    let until = Instant::now() + Duration::from_secs(18);
    let mut view = View::default();
    let mut roots = vec![];
    let mut grants = vec![];
    let mut repos = BTreeMap::new();
    for choice in saved::list(dir).map_err(|_| "常用目录暂不可读")? {
        let mut p = PathBuf::new();
        let Ok(grant) = saved::authorize(dir, choice.id, false, |path| {
            p = PathBuf::from(path);
            true
        }) else {
            view.partial = true;
            continue;
        };
        if !allowed(&p, &[normal(&p)]) {
            continue;
        }
        roots.push(normal(&p));
        grants.push((choice.id, grant));
        if p.join(".git").is_dir() {
            repos.insert(normal(&p), p);
        }
    }
    let panel = if roots.is_empty() {
        json!({"items":[]})
    } else {
        review::panel(dir).map_err(|_| "盘点不可读，请在 Workspace 管理中重新扫描")?
    };
    let rows = panel["items"].as_array().ok_or("盘点数据不完整")?;
    // The project index includes checkouts without a cleanup candidate. Reuse
    // its repository pointers only; an old scan never grants directory access.
    if !roots.is_empty() {
        match review::workspace::projects::list(dir) {
            Ok(groups) => {
                for group in groups {
                    let repo = Path::new(text(&group["repo"]));
                    if group["common"].is_string() && allowed(repo, &roots) {
                        repos.insert(normal(repo), PathBuf::from(display(repo)));
                    }
                }
            }
            Err(_) => view.partial = true,
        }
    }
    for row in rows.iter().filter(|row| row["kind"].is_null()) {
        let repo = Path::new(text(&row["repo"]));
        if allowed(repo, &roots) {
            repos.insert(normal(repo), PathBuf::from(display(repo)));
        }
    }
    let source = Source {
        roots: &roots,
        rows,
        observed: panel["summary"]["time"].as_u64(),
        until,
    };
    for (key, repo) in repos {
        if view.items.len() >= MAX_TREES || Instant::now() >= until {
            view.partial = true;
            break;
        }
        if source.repo(&repo, &mut view).is_none() {
            view.partial = true;
            view.items.push(
                json!({"project":repo.file_name().unwrap_or_default().to_string_lossy(),
                "id":digest(&key.to_string_lossy()),"main":true,"path":display(&repo),
                "error":"Git 元数据或仓库配置不可核验"}),
            );
        }
    }
    if grants
        .iter()
        .any(|(id, _)| saved::authorize(dir, *id, false, |_| true).is_err())
    {
        return Err("常用目录授权已变化，请刷新".into());
    }
    view.events
        .sort_by_key(|r| std::cmp::Reverse(r["time"].as_u64()));
    Ok(
        json!({"scope":"本机","partial":view.partial,"items":view.items,"events":view.events,"outside":view.outside}),
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    fn run(repo: &Path, args: &[&str]) {
        let out = Command::new(GIT)
            .current_dir(repo)
            .env("GIT_CONFIG_GLOBAL", "NUL")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .args([
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.invalid",
                "-c",
                "core.hooksPath=NUL",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{args:?} {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    #[test]
    fn distinguishes_conflict_divergence_and_absence() {
        let mut row = json!({});
        status(
            "# branch.upstream origin/dev\0# branch.ab +4 -3\0u UU conflict\x001 M. changed\0? extra\0",
            &mut row,
        );
        assert_eq!(
            row,
            json!({"upstream":"origin/dev","ahead":4,"behind":3,"changed":1,"untracked":1,"conflicts":1})
        );
        let mut missing = json!({});
        status("# branch.upstream origin/gone\0", &mut missing);
        assert!(missing["ahead"].is_null());
        assert_eq!(
            github("git@github.com:org/demo.git").as_deref(),
            Some("org/demo")
        );
        assert!(github("https://secret@github.com/org/demo").is_none());
        assert!(!allowed(
            Path::new(r"D:\safe\.codex\t"),
            &[PathBuf::from(r"d:\safe")]
        ));
    }

    #[test]
    fn saved_checkout_and_linked_worktree_are_read_only_and_revocable() -> crate::Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("repo");
        let tree = temp.path().join("work");
        let dir = temp.path().join("state");
        fs::create_dir(&dir)?;
        run(temp.path(), &["init", "-b", "main", "repo"]);
        run(&root, &["commit", "--allow-empty", "-m", "base"]);
        run(
            &root,
            &[
                "remote",
                "add",
                "origin",
                "https://github.com/owner/sample.git",
            ],
        );
        run(&root, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
        run(
            &root,
            &[
                "symbolic-ref",
                "refs/remotes/origin/HEAD",
                "refs/remotes/origin/main",
            ],
        );
        run(&root, &["branch", "--set-upstream-to=origin/main", "main"]);
        run(&root, &["commit", "--allow-empty", "-m", "local only"]);
        run(&root, &["worktree", "add", "-b", "feature", "../work"]);
        run(&tree, &["commit", "--allow-empty", "-m", "feature only"]);
        fs::write(tree.join("draft.txt"), "draft")?;
        fs::create_dir(tree.join(".codex"))?;
        fs::write(tree.join(".codex").join("ignored"), "private fixture")?;
        assert!(query(&dir)?["items"].as_array().unwrap().is_empty());
        let first = saved::remember(&dir, &root)?;
        let before = query(&dir)?;
        assert_eq!(before["items"].as_array().unwrap().len(), 1, "{before}");
        assert_eq!(before["outside"], 1, "{before}");
        let other = saved::remember(&dir, &tree)?;
        let data = query(&dir)?;
        let items = data["items"].as_array().unwrap();
        assert_eq!(items.len(), 2, "{data}");
        assert_eq!(items[0]["project"], "owner/sample", "{data}");
        assert_eq!(items[0]["changed"], 0, "{data}");
        assert_eq!(items[0]["ahead"], 1, "{data}");
        assert_eq!(items[1]["untracked"], 1, "{data}");
        assert_eq!(items[1]["contained"], false, "{data}");
        assert_eq!(data["events"].as_array().unwrap().len(), 3, "{data}");
        assert!(data["events"][0]["commit"].as_str().is_some_and(oid));
        run(
            &root,
            &["update-ref", "refs/remotes/origin/main", "feature"],
        );
        let behind = query(&dir)?;
        assert_eq!(behind["items"][0]["behind"], 1, "{behind}");
        run(
            &root,
            &["branch", "--set-upstream-to=origin/main", "feature"],
        );
        run(&root, &["switch", "-c", "side", "main~1"]);
        run(&root, &["commit", "--allow-empty", "-m", "other side"]);
        run(&root, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
        run(&root, &["switch", "main"]);
        let split = query(&dir)?;
        assert_eq!(split["items"][0]["ahead"], 1, "{split}");
        assert_eq!(split["items"][0]["behind"], 1, "{split}");
        run(&root, &["merge", "--ff-only", "feature"]);
        let merged = query(&dir)?;
        assert_eq!(merged["items"][1]["contained"], true, "{merged}");
        assert_eq!(merged["items"][1]["untracked"], 1);
        assert_eq!(fs::read_to_string(tree.join("draft.txt"))?, "draft");
        run(&tree, &["switch", "--detach"]);
        let detached = query(&dir)?;
        assert!(detached["items"][1]["branch"].is_null());
        saved::forget(&dir, first)?;
        saved::forget(&dir, other)?;
        assert!(query(&dir)?["items"].as_array().unwrap().is_empty());
        Ok(())
    }

    #[test]
    fn project_index_includes_primary_without_cleanup_entry() -> crate::Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = temp.path().join("state");
        let root = temp.path().join("projects");
        fs::create_dir(&dir)?;
        fs::create_dir(&root)?;
        run(&root, &["init", "-b", "main", "demo"]);
        run(
            &root.join("demo"),
            &["commit", "--allow-empty", "-m", "example"],
        );
        let grant = saved::remember(&dir, &root)?;
        assert_eq!(query(&dir)?["items"], json!([]));
        review::workspace::scan(&dir, &[root], false, || true)?;
        let data = query(&dir)?;
        assert_eq!(data["items"][0]["main"], true, "{data}");
        assert_eq!(data["events"][0]["title"], "example");
        saved::forget(&dir, grant)?;
        assert_eq!(query(&dir)?["items"], json!([]));
        Ok(())
    }

    #[test]
    fn existing_panel_rechecks_paths_and_rejects_external_git_config() -> crate::Result<()> {
        let temp = tempfile::tempdir()?;
        let scope = temp.path().join("projects");
        let root = scope.join("repo");
        let tree = scope.join("checkout");
        let dir = temp.path().join("state");
        fs::create_dir(&scope)?;
        fs::create_dir(&dir)?;
        run(&scope, &["init", "-b", "main", "repo"]);
        run(&root, &["commit", "--allow-empty", "-m", "base"]);
        run(&root, &["worktree", "add", "-b", "review", "../checkout"]);
        saved::remember(&dir, &scope)?;
        review::unresolved(&dir, &scope, &root, "待核验")?;
        assert_eq!(query(&dir)?["items"].as_array().unwrap().len(), 2);
        fs::rename(&tree, scope.join("moved"))?;
        let missing = query(&dir)?;
        assert_eq!(missing["items"][1]["error"], "目录缺失", "{missing}");
        fs::create_dir(&tree)?;
        fs::write(tree.join(".git"), "gitdir: ../outside")?;
        let invalid = query(&dir)?;
        assert_eq!(
            invalid["items"][1]["error"], "Git 登记不匹配或目录不可核验",
            "{invalid}"
        );
        run(&root, &["config", "filter.invalid.clean", "invalid"]);
        let blocked = query(&dir)?;
        assert_eq!(blocked["partial"], true);
        assert!(blocked["events"].as_array().unwrap().is_empty());
        assert!(blocked["items"][0]["error"].is_string());
        Ok(())
    }
}
