//! Local Git evidence for WI-056. Removal is separately gated in patrol.
use serde_json::{Value, json};
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

type R<T> = Result<T, String>;
fn git(dir: &Path, args: &[&str]) -> R<String> {
    use std::os::windows::process::CommandExt;
    let mut cmd = Command::new(r"C:\Program Files\Git\cmd\git.exe");
    cmd.creation_flags(0x08000000);
    for (name, _) in env::vars_os() {
        if name.to_string_lossy().starts_with("GIT_") {
            cmd.env_remove(name);
        }
    }
    let out = cmd
        .current_dir(dir)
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
        ])
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "NUL")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_ALLOW_PROTOCOL", "")
        .env("GIT_TERMINAL_PROMPT", "0")
        .args(args)
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(format!("unverified: {}", args[0]));
    }
    String::from_utf8(out.stdout)
        .map(|s| s.trim_end_matches(['\r', '\n']).to_owned())
        .map_err(|_| "non-utf8".into())
}
fn real(p: &Path) -> R<PathBuf> {
    p.canonicalize().map_err(|_| "missing-path".into())
}
fn field<'a>(row: &'a str, key: &str) -> Option<&'a str> {
    row.split('\0').find_map(|s| s.strip_prefix(key))
}
fn changes(d: &Path, from: &str, to: &str) -> R<Vec<String>> {
    Ok(git(
        d,
        &[
            "diff-tree",
            "--no-ext-diff",
            "--no-textconv",
            "--no-renames",
            "-r",
            "--name-only",
            "-z",
            from,
            to,
            "--",
        ],
    )?
    .split_terminator('\0')
    .map(String::from)
    .collect())
}
struct Scan<'a> {
    root: &'a Path,
    common: PathBuf,
    scope: PathBuf,
    target: String,
    tip: String,
    prior: Value,
}
impl Scan<'_> {
    fn inspect(&self, row: &str, main: bool, out: &mut Value) -> R<&'static str> {
        if main {
            return Ok("primary");
        }
        if field(row, "locked").is_some() {
            return Ok("locked");
        }
        if field(row, "prunable").is_some() {
            return Ok("stale-registration");
        }
        let Some(branch) = field(row, "branch ") else {
            return Ok("detached");
        };
        if branch == self.target {
            return Ok("integration-branch");
        }
        let head = field(row, "HEAD ").ok_or("missing-head")?;
        let dir = real(Path::new(field(row, "worktree ").ok_or("missing-path")?))?;
        if dir == self.scope || !dir.starts_with(&self.scope) {
            return Ok("outside-scope");
        }
        let path = |flag| {
            git(&dir, &["rev-parse", "--path-format=absolute", flag])
                .and_then(|s| real(Path::new(&s)))
        };
        if path("--git-common-dir")? != self.common
            || path("--show-toplevel")? != dir
            || git(&dir, &["symbolic-ref", "HEAD"])? != branch
            || git(&dir, &["rev-parse", "HEAD"])? != head
        {
            return Ok("identity-changed");
        }
        let admin = path("--git-dir")?;
        let identity = json!([
            self.common,
            admin,
            dir,
            branch,
            self.target,
            fs::metadata(&admin).ok().and_then(|m| m.created().ok())
        ]);
        out["identity"] = identity.clone();
        if [
            "MERGE_HEAD",
            "REBASE_HEAD",
            "CHERRY_PICK_HEAD",
            "REVERT_HEAD",
            "rebase-apply",
            "rebase-merge",
            "sequencer",
            "index.lock",
            "BISECT_LOG",
        ]
        .iter()
        .any(|f| admin.join(f).try_exists().unwrap_or(true))
        {
            return Ok("operation-active");
        }
        if git(&dir, &["ls-files", "-v", "-z"])?
            .split_terminator('\0')
            .any(|l| !l.starts_with("H "))
        {
            return Ok("hidden-index-entry");
        }
        if git(&dir, &["ls-files", "--stage", "-z"])?
            .split_terminator('\0')
            .any(|l| l.starts_with("160000 "))
        {
            return Ok("submodule");
        }
        let status = git(
            &dir,
            &[
                "status",
                "--porcelain=v1",
                "-z",
                "--ignored",
                "--untracked-files=normal",
                "--ignore-submodules=none",
            ],
        )?;
        if !status.is_empty() && !integration::rebuildable(&dir, self.root, &status) {
            return Ok(if status.starts_with("!!") {
                "ignored-content"
            } else {
                "local-changes"
            });
        }
        let d = self.root;
        let tip = &self.tip;
        let base = git(d, &["merge-base", "--all", head, tip])?;
        if base.lines().count() != 1 {
            return Ok("ambiguous-base");
        }
        if base != head {
            let delta = changes(d, &base, head)?;
            let remaining = changes(d, head, tip)?;
            if !delta.is_empty() && delta.iter().all(|p| !remaining.contains(p)) {
                if let Some(proof) = integration::rewrite(d, &dir, branch, &base, head, tip)? {
                    out["proof"] = json!(proof);
                    out["base"] = json!(base);
                    return Ok("git-candidate");
                }
                return Ok("content-equivalent-review");
            }
            out["base"] = json!(base);
            return Ok("not-integrated");
        }
        // Only trust an earlier observation when the exact tip was already independent.
        let previous = self.prior["rows"].as_array().and_then(|a| {
            a.iter().find(|r| {
                r["identity"] == identity && r["head"] == head && r["reason"] == "not-integrated"
            })
        });
        let mut start = None;
        if previous.is_some()
            && let Some(old) = self.prior["tip"]
                .as_str()
                .filter(|s| s.len() == head.len() && s.bytes().all(|b| b.is_ascii_hexdigit()))
            && git(d, &["merge-base", "--all", old, tip])? == old
        {
            let b = git(d, &["merge-base", "--all", old, head])?;
            if b != head && b.lines().count() == 1 {
                start = Some(b);
                out["proof"] = json!("observed-transition");
            }
        }
        if start.is_none() {
            // Require a local branch commit and the corresponding named merge on the target.
            let name = branch.strip_prefix("refs/heads/").ok_or("invalid-branch")?;
            let source = git(d, &["reflog", "show", "-1", "--format=%H%x09%gs", branch])?;
            // A new checkout of an old merged branch inherits the branch log,
            // but its own HEAD log starts with checkout/reset, not that commit.
            let local = git(
                &dir,
                &["reflog", "show", "-1", "--format=%H%x09%gs", "HEAD"],
            )?;
            if source != local || !source.starts_with(&format!("{head}\tcommit: ")) {
                return Ok("contained-no-work-proof");
            }
            let log = git(
                d,
                &["reflog", "show", "-128", "--format=%H%x09%gs", &self.target],
            )?;
            let entries: Vec<_> = log.lines().filter_map(|s| s.split_once('\t')).collect();
            for pair in entries.windows(2) {
                let (after, msg) = pair[0];
                let before = pair[1].0;
                if !msg.starts_with(&format!("merge {name}: ")) {
                    continue;
                }
                if after != head
                    && !git(d, &["show", "-s", "--format=%P", after])?
                        .split_whitespace()
                        .skip(1)
                        .any(|p| p == head)
                {
                    continue;
                }
                if git(d, &["merge-base", after, tip])? != after {
                    continue;
                }
                let b = git(d, &["merge-base", "--all", before, head])?;
                if b != head && b.lines().count() == 1 {
                    start = Some(b);
                    out["proof"] = json!("local-merge-record");
                    break;
                }
            }
        }
        let Some(start) = start else {
            return Ok("contained-no-merge-proof");
        };
        let delta = changes(d, &start, head)?;
        if delta.is_empty() {
            return Ok("empty-change");
        }
        let remaining = changes(d, head, tip)?;
        if delta.iter().any(|p| remaining.contains(p)) {
            return Ok("landed-paths-changed");
        }
        if git(&dir, &["rev-parse", "HEAD"])? != head
            || git(d, &["rev-parse", &self.target])? != *tip
        {
            return Ok("refs-changed");
        }
        out["base"] = json!(start);
        Ok("git-candidate")
    }
}
// Test inputs only. The CLI has no authority to assert that a tree is idle.
fn preview_gate(reason: &str, usage: &str, hub: &str) -> &'static str {
    match (reason, usage, hub) {
        ("git-candidate", "idle", "unbound" | "confirmed") => "review-only",
        ("git-candidate", "busy", _) => "occupied",
        ("git-candidate", "idle", _) => "delivery-unverified",
        ("git-candidate", _, _) => "usage-unverified",
        _ => "git-hold",
    }
}

#[test]
fn simulated_resource_and_delivery_gates() {
    for (usage, hub, expected) in [
        ("idle", "unbound", "review-only"),
        ("idle", "confirmed", "review-only"),
        ("idle", "pending", "delivery-unverified"),
        ("busy", "confirmed", "occupied"),
        ("unknown", "unbound", "usage-unverified"),
        ("unknown", "confirmed", "usage-unverified"),
    ] {
        assert_eq!(preview_gate("git-candidate", usage, hub), expected);
        assert_eq!(preview_gate("local-changes", usage, hub), "git-hold");
    }
}

mod delivery;
mod integration;
pub mod patrol;
pub fn preview(repo: &Path, branch: &str, scope: &Path, prior: Value) -> R<Value> {
    let root = real(repo)?;
    let target = format!("refs/heads/{branch}");
    git(&root, &["check-ref-format", &target])?;
    let tip = git(&root, &["rev-parse", "--verify", &target])?;
    let common = real(Path::new(&git(
        &root,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )?))?;
    let scan = Scan {
        root: &root,
        scope: real(scope)?,
        common,
        target,
        tip,
        prior,
    };
    let list = git(&root, &["worktree", "list", "--porcelain", "-z"])?;
    let mut rows = Vec::new();
    for (i, row) in list.split("\0\0").filter(|s| !s.is_empty()).enumerate() {
        let mut value = json!({"path":field(row,"worktree "), "branch":field(row,"branch "), "head":field(row,"HEAD "), "usage":"unknown","action":"keep"});
        value["reason"] = match scan.inspect(row, i == 0, &mut value) {
            Ok(v) => json!(v),
            Err(e) => json!(e),
        };
        value["gate"] = json!(preview_gate(
            value["reason"].as_str().unwrap_or_default(),
            "unknown",
            "unknown"
        ));
        rows.push(value)
    }
    Ok(json!({"preview":true,"target":scan.target,"tip":scan.tip,"rows":rows}))
}
