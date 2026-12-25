//! Read-only remote evidence. Never fetch into a user checkout, edit refs or push.
use super::{patrol::Policy, *};
use crate::review::PullRequest;

pub(super) fn origin(repo: &Path) -> R<Option<String>> {
    let remotes = git(repo, &["remote"])?;
    if remotes.is_empty() {
        return Ok(None);
    }
    if remotes != "origin" {
        return Err("远端来源不唯一".into());
    }
    let url = git(
        repo,
        &[
            "config",
            "--local",
            "--no-includes",
            "--get-all",
            "remote.origin.url",
        ],
    )?;
    let name = [
        "https://github.com/",
        "git@github.com:",
        "ssh://git@github.com/",
    ]
    .iter()
    .find_map(|s| url.strip_prefix(s))
    .ok_or("远端未受支持，保留")?;
    let name = name.strip_suffix(".git").unwrap_or(name);
    PullRequest::parse(&format!("https://github.com/{name}/pull/1")).map_err(|_| "远端身份未知")?;
    Ok(Some(name.to_string()))
}
fn safe(branch: &str) -> bool {
    !branch.is_empty()
        && branch.len() <= 220
        && branch.split('/').all(|c| {
            !c.is_empty()
                && !c.starts_with('.')
                && c.bytes()
                    .all(|v| v.is_ascii_alphanumeric() || b"._-".contains(&v))
        })
}
fn oid(s: &str) -> bool {
    s.len() == 40 && s.bytes().all(|v| v.is_ascii_hexdigit())
}
type Api<'a> = dyn Fn(&str, &str) -> crate::Result<String> + 'a;

#[derive(Debug, PartialEq, Eq)]
struct Remote {
    tip: String,
    pr: Option<(u64, String, String)>,
}
fn inspect(get: &Api, repo: &str, target: &str, branch: &str, head: &str) -> crate::Result<Remote> {
    if !safe(target) || !safe(branch) || !oid(head) {
        return Err("invalid git reference".into());
    }
    let owner = repo.split_once('/').ok_or("owner")?.0;
    let pre = format!("repos/{repo}");
    let tip = get(&format!("{pre}/git/ref/heads/{target}"), ".object.sha")?;
    if !oid(&tip) {
        return Err("missing tip".into());
    }
    let refs = get(
        &format!("{pre}/git/matching-refs/heads/{branch}"),
        &format!(r#"[.[] | select(.ref=="refs/heads/{branch}") | .object.sha] | @json"#),
    )?;
    let refs: Vec<String> = serde_json::from_str(&refs)?;
    if !refs.is_empty() && refs != [head] {
        return Err("remote branch changed".into());
    }
    let pulls = get(
        &format!("{pre}/pulls?state=all&head={owner}:{branch}&per_page=100"),
        "[.[] | [.number,.head.sha,.base.ref,.state,.merged_at,.merge_commit_sha,.title,.head.repo.id,.base.repo.id]] | @json",
    )?;
    let rows: Vec<Value> = serde_json::from_str(&pulls)?;
    if rows.len() >= 100 {
        return Err("incomplete".into());
    }
    let mut pr = None;
    for r in rows {
        if r[3] != "closed" {
            return Err("active PR".into());
        }
        if r[1] != head {
            continue;
        }
        if pr.is_some()
            || r[2] != target
            || r[4].is_null()
            || r[7] != r[8]
            || r[7].as_u64().unwrap_or(0) == 0
        {
            return Err("ambiguous delivery".into());
        }
        pr = Some((
            r[0].as_u64().ok_or("PR")?,
            r[5].as_str().filter(|v| oid(v)).ok_or("merge")?.to_owned(),
            r[6].as_str().ok_or("title")?.to_owned(),
        ));
    }
    Ok(Remote { tip, pr })
}
fn unchanged(
    get: &Api,
    repo: &str,
    anchor: &str,
    tip: &str,
    paths: &[String],
) -> crate::Result<()> {
    if paths.is_empty() || !oid(anchor) || !oid(tip) {
        return Err("no proof".into());
    }
    if anchor == tip {
        return Ok(());
    }
    let raw = get(
        &format!("repos/{repo}/compare/{anchor}...{tip}?per_page=1"),
        "[.status,.merge_base_commit.sha,(.files|length),[.files[]|.filename,.previous_filename // empty]] | @json",
    )?;
    let (status, base, count, files): (String, String, usize, Vec<String>) =
        serde_json::from_str(&raw)?;
    if status != "ahead"
        || base != anchor
        || count >= 300
        || files.len() < count
        || paths.iter().any(|p| files.contains(p))
    {
        return Err("target changed".into());
    }
    Ok(())
}
fn hub(
    pin: [u8; 32],
    repo: &str,
    pr: &(u64, String, String),
    branch: &str,
    target: &str,
    head: &str,
    live: &impl Fn() -> bool,
) -> crate::Result<String> {
    let re = regex::Regex::new(r"(?i)(?:^|[^a-z0-9])([a-z][a-z0-9]{1,14})-([0-9]{1,8})\b")?;
    let key = re
        .captures(&pr.2)
        .or_else(|| re.captures(branch))
        .ok_or("no ticket")?;
    let key = format!("{}-{}", key[1].to_ascii_uppercase(), &key[2]);
    let reader = PullRequest::parse(&format!("https://github.com/{repo}/pull/{}", pr.0))?;
    let e = reader.hub_delivery(pin, &key, live)?;
    let binding = e.binding.as_ref().ok_or("no binding")?;
    if e.source != branch || e.target != target || e.head != head || e.merge.as_ref() != Some(&pr.1)
    {
        return Err("mismatch".into());
    }
    crate::tools::proposal::evidence::require_done(
        &key,
        (
            &binding.ticket,
            &binding.execution,
            &binding.snapshot,
            &binding.digest,
        ),
        branch,
        target,
        live,
    )?;
    Ok(binding.digest.clone())
}
pub(super) fn check(
    p: &Policy,
    dir: &Path,
    scan: &Value,
    row: &Value,
    pin: Option<[u8; 32]>,
    live: &impl Fn() -> bool,
) -> R<String> {
    let managed = p
        .repo
        .join(".wumode/project.yaml")
        .try_exists()
        .map_err(|_| "Hub 身份未知")?
        || p.repo
            .join(".witchup/project.yaml")
            .try_exists()
            .map_err(|_| "Hub 身份未知")?
        || dir
            .join(".wumode/project.yaml")
            .try_exists()
            .map_err(|_| "Hub 身份未知")?
        || dir
            .join(".witchup/project.yaml")
            .try_exists()
            .map_err(|_| "Hub 身份未知")?
        || dir.starts_with(p.repo.join(".wumode"))
        || dir.starts_with(p.repo.join(".witchup"));
    let Some(repo) = origin(&p.repo)? else {
        if managed {
            return Err("缺少 Hub 交付绑定".into());
        }
        if row["reason"] != "git-candidate" {
            return Err("尚未合入".into());
        }
        return Ok(String::new());
    };
    let pin = pin.ok_or("缺少可信 GitHub 客户端")?;
    let head = row["head"].as_str().ok_or("HEAD 未知")?;
    let branch = row["branch"]
        .as_str()
        .and_then(|b| b.strip_prefix("refs/heads/"))
        .ok_or("分支未知")?;
    let tip = scan["tip"].as_str().ok_or("目标未知")?;
    let base = row["base"].as_str().ok_or("缺少基线")?;
    let paths = changes(&p.repo, base, head)?;
    if row["reason"] == "not-integrated" {
        let local = git(dir, &["reflog", "show", "-1", "--format=%H%x09%gs", "HEAD"])?;
        if !local.starts_with(&format!("{head}\tcommit: "))
            || local
                != git(
                    &p.repo,
                    &[
                        "reflog",
                        "show",
                        "-1",
                        "--format=%H%x09%gs",
                        &format!("refs/heads/{branch}"),
                    ],
                )?
        {
            return Err("缺少当前工作树的独立提交证据".into());
        }
    }
    let flow = git(
        &p.repo,
        &[
            "config",
            "--local",
            "--no-includes",
            "--list",
            "--name-only",
        ],
    )?
    .lines()
    .any(|key| key == "gitflow.branch.develop");
    let remote = PullRequest::with_api(pin, live, |get| {
        if !flow && !(row["proof"]=="local-merge-record" && super::patrol::creation_target(&p.repo,row["branch"].as_str().unwrap_or("")).as_ref()==Some(&p.target)) && get(&format!("repos/{repo}"), ".default_branch")? != p.target {
            return Err("default changed".into());
        }
        let remote = inspect(get, &repo, &p.target, branch, head)?;
        if row["reason"] == "not-integrated" {
            // A different machine landed the branch. Verify the exact PR head,
            // its actual file set and any subsequent changes to the target.
            let Some((id, merge, _)) = remote.pr.as_ref() else {
                // No PR: only accept the exact published head in target history.
                let current = get(
                    &format!("repos/{repo}/git/ref/heads/{branch}"),
                    ".object.sha",
                )?;
                if current != head {
                    return Err("source changed".into());
                }
                unchanged(get, &repo, head, &remote.tip, &paths)?;
                return Ok(remote);
            };
            let proof = get(
                &format!("repos/{repo}/pulls/{id}"),
                "[.merged,.head.sha,.base.ref,.merge_commit_sha] | @json",
            )?;
            if serde_json::from_str::<Value>(&proof)? != json!([true, head, p.target, merge]) {
                return Err("PR changed".into());
            }
            let raw = get(
                &format!("repos/{repo}/pulls/{id}/files?per_page=100"),
                "[.[]|.filename,.previous_filename // empty] | @json",
            )?;
            let affected: Vec<String> = serde_json::from_str(&raw)?;
            if affected.len() >= 100 || paths.iter().any(|v| !affected.contains(v)) {
                return Err("incomplete PR".into());
            }
            unchanged(get, &repo, merge, &remote.tip, &affected)?;
        } else {
            unchanged(get, &repo, tip, &remote.tip, &paths)?;
        }
        Ok(remote)
    })
    .map_err(|_| "远端尚未确认合入、存在新改动或连接不可用")?;
    if let Some((_, merge, _)) = &remote.pr {
        if row["reason"] != "not-integrated" && merge != tip {
            PullRequest::with_api(pin, live, |get| {
                unchanged(get, &repo, merge, &remote.tip, &paths)
            })
            .map_err(|_| "PR 合入后内容已变化")?;
        }
    }
    let digest = if managed {
        let pr = remote.pr.as_ref().ok_or("Hub 交付缺少已合并 PR")?;
        hub(pin, &repo, pr, branch, &p.target, head, live)
            .map_err(|_| "Hub 工单、PR 或交付快照未通过核验")?
    } else {
        String::new()
    };
    Ok(format!(
        "{repo}:{}:{:?}:{digest}",
        remote.tip,
        remote.pr.as_ref().map(|p| p.0)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cross_device_checks() {
        let head = "1".repeat(40);
        let tip = "2".repeat(40);
        let query = |other: bool, open: bool| {
            inspect(
                &|url, _| {
                    if url.contains("matching-refs") {
                        return Ok(json!([if other { &tip } else { &head }]).to_string());
                    }
                    if url.contains("pulls?") {
                        return Ok(json!([[
                            31,
                            head,
                            "develop",
                            if open { "open" } else { "closed" },
                            "merged",
                            tip,
                            "WI-073",
                            1,
                            1
                        ]])
                        .to_string());
                    }
                    Ok(tip.clone())
                },
                "owner/repo",
                "develop",
                "topic",
                &head,
            )
        };
        assert!(query(false, false).unwrap().pr.is_some());
        assert!(query(true, false).is_err());
        assert!(query(false, true).is_err());
        for (file, ok) in [("other", true), ("feature", false)] {
            assert_eq!(
                unchanged(
                    &|_, _| Ok(json!(["ahead", head, 1, [file]]).to_string()),
                    "o/r",
                    &head,
                    &tip,
                    &["feature".into()]
                )
                .is_ok(),
                ok
            );
        }
    }

    #[test]
    #[ignore = "requires pinned read-only Hub and GitHub access"]
    fn current_patrol_delivery() -> crate::Result<()> {
        use sha2::{Digest, Sha256};
        let pin = Sha256::digest(fs::read(r"C:\Program Files\GitHub CLI\gh.exe")?).into();
        let repo = "zxy920319/WuMode-Deck";
        let branch = "codex/wi069-072-inventory";
        let head = "0ba86f43cfde3f4f80958ee0d053bc53d8fb654a";
        let remote = PullRequest::with_api(pin, &|| true, |get| {
            inspect(get, repo, "main", branch, head)
        })?;
        let pr = remote.pr.as_ref().ok_or("no current PR")?;
        assert_eq!(pr.0, 31);
        assert!(!hub(pin, repo, pr, branch, "main", head, &|| true)?.is_empty());
        Ok(())
    }
}
