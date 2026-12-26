//! Optional delivery. Only the desktop can publish, never the Codex turn.
use super::*;
use crate::review::PullRequest;
const GH: &str = r"C:\Program Files\GitHub CLI\gh.exe";
const GIT: &str = r"C:\Program Files\Git\cmd\git.exe";
pub(super) const INSTRUCTIONS: &str = r#"
用户已选择由桌面在完成后创建草稿 PR，仍禁止你提交或推送。只有测试通过且所有验收有证据时才返回 done。此时 JSON 还必须包含 passed:true、files（本次应提交的全部变更文件相对路径数组）、evidence（键为各验收 ID，值为具体测试和结果。如有目标另加 goal.status=achieved、goal.result、goal.evidence、goal.gaps 四个字符串）。不能满足时继续修复或说明阻碍。"#;

fn evidence(ticket: &Value, a: &Value) -> Result<Value> {
    let d = &ticket["definition"];
    let criteria = d["acceptance"].as_array().ok_or("criteria")?;
    if ticket["type"] != "code"
        || criteria.is_empty()
        || a["passed"] != true
        || a["state"] != "done"
    {
        return Err("verification".into());
    }
    let mut keys = vec![];
    for ac in criteria {
        if !ac["check"].is_null() && ac["check"] != "" {
            return Err("manual check".into());
        }
        keys.push(field(ac, "id")?);
    }
    if d["goal"].as_str().is_some_and(|s| !s.trim().is_empty()) {
        keys.extend(["goal.status", "goal.result", "goal.evidence", "goal.gaps"]);
        if a["evidence"]["goal.status"] != "achieved" {
            return Err("goal".into());
        }
    }
    let map = a["evidence"].as_object().ok_or("evidence")?;
    if keys.len() != map.len()
        || keys.iter().any(|k| {
            map.get(*k)
                .and_then(Value::as_str)
                .is_none_or(|s| s.trim().is_empty() || s.len() > 3000 || sensitive(s))
        })
    {
        return Err("incomplete evidence".into());
    }
    Ok(a["evidence"].clone())
}

fn adapter(
    image: &str,
    args: &[&str],
    cwd: &Path,
    input: &[u8],
    active: &impl Fn() -> bool,
) -> Result<Vec<u8>> {
    if !active() {
        return Err("withdrawn".into());
    }
    let mut env = environment(&profile()?)?;
    for (k, v) in [
        ("GH_PROMPT_DISABLED", "1"),
        ("GIT_CONFIG_GLOBAL", "NUL"),
        ("GIT_CONFIG_NOSYSTEM", "1"),
        ("GIT_ALLOW_PROTOCOL", "https"),
        ("GIT_TERMINAL_PROMPT", "0"),
    ] {
        env.insert(k.into(), v.into());
    }
    let out = Run {
        image: Path::new(image),
        args,
        cwd,
        input,
        env,
        single_process: false,
        timeout: Duration::from_secs(50),
    }
    .execute(|_| Ok(()), active)?;
    if out.code != 0 {
        return Err("delivery adapter".into());
    }
    Ok(out.stdout)
}

pub(super) fn draft(
    b: &Binding,
    tree: &TaskTree,
    ctx: &Value,
    info: &Value,
    save: impl FnMut(&str) -> Result<()>,
    active: &impl Fn() -> bool,
) -> Result<Value> {
    draft_with(
        b,
        tree,
        ctx,
        info,
        save,
        active,
        |image, args, cwd, input| adapter(image, args, cwd, input, active),
    )
}
fn draft_with(
    b: &Binding,
    tree: &TaskTree,
    ctx: &Value,
    info: &Value,
    save: impl FnMut(&str) -> Result<()>,
    active: &impl Fn() -> bool,
    run: impl Fn(&str, &[&str], &Path, &[u8]) -> Result<Vec<u8>>,
) -> Result<Value> {
    let mut save = save;
    let a: Value = serde_json::from_str(field(info, "answer")?)?;
    let ticket = &ctx["context"]["ticket"];
    let evidence = evidence(ticket, &a)?;
    let branch = field(ticket, "work_branch")?;
    let repo = b
        .remote
        .strip_prefix("https://github.com/")
        .and_then(|s| s.strip_suffix(".git"))
        .ok_or("remote")?;
    let root = tree.path();
    if !b.allow_delivery
        || !branch.starts_with("codex/")
        || branch == b.target
        || info["branch"] != branch
        || ticket["target_branch"] != b.target
        || git(root, &["remote", "get-url", "origin"])? != b.remote
    {
        return Err("scope".into());
    }
    let mut files: Vec<String> = serde_json::from_value(a["files"].clone())?;
    files.sort();
    if files.is_empty()
        || files.len() > 150
        || files.iter().any(|f| {
            f.is_empty()
                || f.contains(['\\', ':', '\n', '\r'])
                || f.split('/').any(|p| {
                    matches!(p, "" | "." | "..")
                        || p.to_lowercase().starts_with(".env")
                        || p.eq_ignore_ascii_case(".wumode")
                        || p.eq_ignore_ascii_case(".witchup")
                        || p.to_lowercase().ends_with(".pem")
                        || p.to_lowercase().ends_with(".key")
                })
        })
    {
        return Err("file scope".into());
    }
    let tmp = tempfile::tempdir()?;
    let github = |path: &str, input: Option<Value>| -> Result<Value> {
        let mut args = vec!["api", "--hostname", "github.com", path];
        let body = if let Some(value) = input {
            args.extend(["--input", "-"]);
            serde_json::to_vec(&value)?
        } else {
            vec![]
        };
        Ok(serde_json::from_slice(&run(GH, &args, tmp.path(), &body)?)?)
    };
    if github(&format!("repos/{repo}"), None)?["id"] != b.github {
        return Err("repository changed".into());
    }
    tree.check(active)?;
    let title = format!(
        "{} · {}",
        field(ctx, "ticket_key")?,
        field(ticket, "title")?
            .chars()
            .take(120)
            .collect::<String>()
    );
    let head = if let Some(saved) = info["publishHead"].as_str() {
        if git(root, &["rev-parse", "HEAD"])? != saved
            || !git(root, &["status", "--porcelain"])?.is_empty()
        {
            return Err("delivery changed".into());
        }
        saved.to_owned()
    } else {
        let mut args = vec!["--literal-pathspecs", "add", "-A", "--"];
        args.extend(files.iter().map(String::as_str));
        git(root, &args)?;
        let names = git(
            root,
            &[
                "-c",
                "core.quotePath=false",
                "diff",
                "--cached",
                "--no-renames",
                "--name-only",
                "HEAD",
            ],
        )?;
        if names.lines().ne(files.iter().map(String::as_str))
            || !git(root, &["diff", "--name-only"])?.is_empty()
            || !git(root, &["ls-files", "--others", "--exclude-standard"])?.is_empty()
        {
            return Err("unreviewed changes".into());
        }
        git(root, &["diff", "--cached", "--check"])?;

        tree.check(active)?;
        git(
            root,
            &[
                "-c",
                "user.name=WuMode",
                "-c",
                "user.email=wumode@users.noreply.github.com",
                "commit",
                "--no-gpg-sign",
                "-m",
                &title,
            ],
        )?;
        let head = git(root, &["rev-parse", "HEAD"])?;
        save(&head)?;
        head
    };
    // Push from a clean bare repository. Never inherit remote rewrites, hooks or helpers from the task.
    let bare = tmp.path().join("publish.git");
    git(tmp.path(), &["init", "--bare", "publish.git"])?;
    let objects = b.repo.join(".git/objects").canonicalize()?;
    std::fs::write(
        bare.join("objects/info/alternates"),
        format!(
            "{}\n",
            objects
                .to_str()
                .ok_or("objects")?
                .trim_start_matches(r"\\?\")
                .replace('\\', "/")
        ),
    )?;
    let reference = format!("refs/heads/{branch}");
    // A lost push receipt is resolved by reading the exact remote ref.
    let exists = if info["publishHead"].is_string() {
        let refs = github(
            &format!("repos/{repo}/git/matching-refs/heads/{branch}"),
            None,
        )?;
        let found = refs
            .as_array()
            .ok_or("branch lookup")?
            .iter()
            .find(|r| r["ref"] == reference);
        if found.is_some_and(|r| r["object"]["sha"] != head) {
            return Err("remote changed".into());
        }
        found.is_some()
    } else {
        false
    };
    if !exists {
        let push_result = run(
            GIT,
            &[
                "-c",
                "core.hooksPath=NUL",
                "-c",
                "credential.helper=!'C:/Program Files/GitHub CLI/gh.exe' auth git-credential",
                "push",
                &format!("--force-with-lease={reference}:"),
                "--",
                &b.remote,
                &format!("{head}:{reference}"),
            ],
            &bare,
            &[],
        );
        if push_result.is_err() {
            let remote = github(&format!("repos/{repo}/git/ref/heads/{branch}"), None)?;
            if remote["object"]["sha"] != head {
                return Err("unconfirmed remote".into());
            }
        }
    }
    let find = || -> Result<Option<Value>> {
        let owner = repo.split('/').next().ok_or("repository")?;
        let path = format!(
            "repos/{repo}/pulls?state=all&head={owner}:{}",
            branch.replace('/', "%2F")
        );
        let rows = github(&path, None)?;
        match rows.as_array().ok_or("PR lookup")?.as_slice() {
            [] => Ok(None),
            [one]
                if one["head"]["sha"] == head
                    && one["head"]["ref"] == branch
                    && one["state"] == "open" =>
            {
                Ok(Some(one.clone()))
            }
            _ => Err("conflicting PR".into()),
        }
    };
    let pr = if let Some(existing) = find()? {
        existing
    } else {
        github(
        &format!("repos/{repo}/pulls"),
        Some(
            json!({"title":title,"base":b.target,"head":branch,"draft":true,"body":info["summary"]}),
        ),
    ).or_else(|_|->Result<Value>{find()?.ok_or("PR not confirmed".into())})?
    };
    let number = pr["number"].as_u64().ok_or("PR")?;
    if pr["head"]["sha"] != head
        || pr["head"]["repo"]["id"] != b.github
        || pr["base"]["ref"] != b.target
        || pr["draft"] != true
    {
        return Err("wrong PR".into());
    }
    Ok(
        json!({"url":format!("https://github.com/{repo}/pull/{number}"),"pr":number,"head":head,"summary":info["summary"],"evidence":evidence,"request":id()?,"plan":id()?}),
    )
}

impl Binding {
    // Driven by the existing idle receiver. Multiple PRs may await review.
    pub(crate) fn settle(&self, dir: &Path, active: impl Fn() -> bool) -> Result<()> {
        if !self.allow_delivery || !active() {
            return Ok(());
        }
        let db = crate::store::control(dir)?;
        if !db.table_exists(None, "mobile_runs")? {
            return Ok(());
        }
        let rows=db.prepare("SELECT request,ticket,snapshot,execution,result FROM mobile_runs WHERE phase='merge'")?
        .query_map([],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,String>(3)?,r.get::<_,Vec<u8>>(4)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
        for (request, ticket, snapshot, e, blob) in rows {
            if !active() {
                break;
            }
            let Ok(mut info) = history::read(&request, &blob) else {
                continue;
            };
            if info["binding"] != serde_json::to_value(self)? || info["delivery"] != true {
                continue;
            }
            let o = Offer {
                request,
                ticket,
                snapshot,
                version: 0,
                sequence: 0,
                reply: None,
                delivery: true,
                agent: "codex".into(),
            };
            let result = self.finish(&o, &e, &info, &active);
            let phase = match result {
                Ok(true) => "done",
                Ok(false) => continue,
                Err(_) => {
                    info["summary"] = json!(format!(
                        "待核对合并、权限和验收回执，将自动复查。{}",
                        field(&info["packet"], "url")?
                    ));
                    "merge"
                }
            };
            if phase == "done" {
                info["summary"] = info["packet"]["summary"].clone()
            }
            db.execute(
                "UPDATE mobile_runs SET result=?,phase=? WHERE request=? AND phase='merge'",
                rusqlite::params![history::seal(&o.request, &info)?, phase, o.request],
            )?;
        }
        Ok(())
    }
    fn finish(&self, o: &Offer, e: &str, info: &Value, active: &impl Fn() -> bool) -> Result<bool> {
        let p = &info["packet"];
        let thread = field(info, "client")?;
        let call = |op: &str, body: Value| -> Result<Value> {
            if !active() {
                return Err("withdrawn".into());
            }
            self.query(thread, op, body)
        };
        let status = call("status", Value::Null)?;
        if status["context"]["grant_id"] != self.grant
            || status["context"]["project_scopes"]["execution:complete"] != true
        {
            return Err("scope".into());
        }
        let tmp = tempfile::tempdir()?;
        let pr = PullRequest::parse(field(p, "url")?)?.check(|path, jq| {
            Ok(String::from_utf8(adapter(
                GH,
                &["api", "--hostname", "github.com", path, "--jq", jq],
                tmp.path(),
                &[],
                active,
            )?)?
            .trim_end()
            .to_owned())
        })?;
        self.close_merged(o, e, info, pr, call)
    }
    fn close_merged(
        &self,
        o: &Offer,
        e: &str,
        info: &Value,
        pr: crate::review::RemoteEvidence,
        call: impl Fn(&str, Value) -> Result<Value>,
    ) -> Result<bool> {
        let selector = json!({"ticket_id":o.ticket});
        let p = &info["packet"];
        if pr.repo_id != self.github
            || pr.source_id != self.github
            || pr.target != self.target
            || info["branch"] != pr.source
            || p["head"] != pr.head
        {
            return Err("PR changed".into());
        }
        if matches!(pr.state, "draft" | "open") {
            return Ok(false);
        }
        if pr.state != "merged" || pr.included != Some(true) || pr.checks.is_none() {
            return Err("merge unverified".into());
        }
        let merge = pr.merge.ok_or("merge")?;
        let current = call("context", selector.clone())?;
        if current["state"] != "done" {
            o.check(self, &current, Some(e))?;
            if current["row_version"] != info["version"]
                || current["context"]["ticket"]["work_branch"] != pr.source
            {
                return Err("changed".into());
            }
            let book = call("manage", json!({"kind":"delivery_status"}))?;
            let plan = &book["context"]["Plans"][&o.ticket];
            let reason = "本次仅交付代码，不发布安装包";
            if !plan["Units"].is_null()
                && !plan["Units"]
                    .as_object()
                    .is_some_and(|units| units.is_empty())
                || plan["Abandoned"] == true
            {
                return Err("existing delivery plan".into());
            }
            if plan.is_null()
                || (plan["Git"] == "unknown" && plan["Reason"].as_str().unwrap_or("").is_empty())
            {
                call(
                    "manage",
                    json!({"kind":"delivery","request_id":p["plan"],"row_version":book["context"]["Revision"],
                  "task":{"Action":"plan","Tickets":[o.ticket],"Targets":{},"Reason":reason,"Commits":[pr.head,merge],"PRs":[p["url"]]}}),
                )?;
            } else if plan["Reason"] != reason
                || !plan["PRs"]
                    .as_array()
                    .is_some_and(|a| a.contains(&p["url"]))
            {
                return Err("delivery plan changed".into());
            }
            let fresh = call("context", selector.clone())?;
            o.check(self, &fresh, Some(e))?;
            if fresh["row_version"] != info["version"] {
                return Err("changed".into());
            }
            let receipt = call(
                "complete",
                json!({"ticket_id":o.ticket,"execution_id":e,"snapshot_id":o.snapshot,"row_version":info["version"],"request_id":p["request"],"summary":p["summary"],"evidence":p["evidence"],"merges":[{"pr":p["pr"],"head":pr.head,"result":merge,"contribution":p["summary"]}]}),
            )?;
            if receipt["state"] != "done" {
                return Err("receipt".into());
            }
        }
        let after = call("context", selector.clone())?;
        let proof = call("evidence", selector)?;
        let outcomes = proof["evidence"]["Outcomes"]
            .as_array()
            .ok_or("missing outcomes")?;
        if after["ticket_id"] != o.ticket
            || after["state"] != "done"
            || !outcomes.iter().any(|outcome| {
                outcome["Merges"].as_array().is_some_and(|rows| {
                    rows.iter()
                        .any(|r| r["result"] == merge && r["head"] == pr.head && r["pr"] == p["pr"])
                }) && p["evidence"]
                    .as_object()
                    .is_some_and(|map| map.iter().all(|(k, v)| outcome["Evidence"][k] == *v))
            })
        {
            return Err("missing proof".into());
        }
        Ok(true)
    }
}
#[test]
fn pr41_b3_wrapped_delivery_keeps_evidence_checks() -> Result<()> {
    let ticket = json!({"type":"code","definition":{"acceptance":[{"id":"AC-1"}]}});
    let complete = json!({"state":"done","summary":"已完成","passed":true,"files":["first.txt"],"evidence":{"AC-1":"verified first"}});
    let (stored, label, _) = accept_development_answer(
        &format!("可以交付。\n```json\n{complete}\n```"),
        1,
        0,
        "Codex",
    )?;
    assert_eq!(label, "待审核");
    assert!(evidence(&ticket, &serde_json::from_str(&stored)?).is_ok());

    let mut missing = complete.clone();
    missing["evidence"] = json!({});
    let (stored, _, _) =
        accept_development_answer(&format!("```json\n{missing}\n```"), 1, 0, "Codex")?;
    assert!(evidence(&ticket, &serde_json::from_str(&stored)?).is_err());

    let mut failed = complete;
    failed["passed"] = json!(false);
    let (stored, _, _) =
        accept_development_answer(&format!("```json\n{failed}\n```"), 1, 0, "Codex")?;
    assert!(evidence(&ticket, &serde_json::from_str(&stored)?).is_err());
    Ok(())
}

#[test]
fn incomplete_evidence_never_publishes() {
    let t = json!({"type":"code","definition":{"acceptance":[{"id":"AC-1"}],"goal":"test"}});
    let mut a = json!({"state":"done","passed":true,"evidence":{"AC-1":"ok"}});
    assert!(evidence(&t, &a).is_err());
    a["evidence"] = json!({"AC-1":"ok","goal.status":"achieved","goal.result":"ok","goal.evidence":"tests","goal.gaps":"none"});
    assert!(evidence(&t, &a).is_ok());
    a["passed"] = json!(false);
    assert!(evidence(&t, &a).is_err());
}

#[test]
fn draft_and_merge_receipt_in_disposable_checkout() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let repo = tmp.path().join("repo");
    let state = tmp.path().join("state");
    std::fs::create_dir(&repo)?;
    std::fs::create_dir(&state)?;
    git(&repo, &["init", "-b", "main"])?;
    git(
        &repo,
        &[
            "-c",
            "user.name=test",
            "-c",
            "user.email=test@example.invalid",
            "commit",
            "--allow-empty",
            "-m",
            "fixture",
        ],
    )?;
    let base = git(&repo, &["rev-parse", "HEAD"])?;
    let remote = "https://github.com/example/disposable.git";
    git(&repo, &["remote", "add", "origin", remote])?;
    let b = Binding {
        repo,
        remote: remote.into(),
        device: id()?,
        grant: id()?,
        github: 1,
        target: "main".into(),
        project: id()?,
        allow_delivery: true,
        authorization: None,
    };
    let o = Offer {
        ticket: id()?,
        snapshot: id()?,
        request: id()?,
        version: 1,
        sequence: 0,
        delivery: true,
        reply: None,
        agent: "codex".into(),
    };
    let e = id()?;
    let branch = "codex/test";
    assert!(
        TaskTree::mobile(
            &state,
            &b.repo,
            &base,
            branch,
            || Err("claim denied".into()),
            || true
        )
        .is_err()
    );
    assert!(git(&b.repo, &["branch", "--list", branch])?.is_empty());
    let tree = TaskTree::mobile(&state, &b.repo, &base, branch, || Ok(()), || true)?;
    assert!(
        TaskTree::mobile(
            &state,
            &b.repo,
            &base,
            branch,
            || panic!("existing branch must fail before claim"),
            || true
        )
        .is_err()
    );
    std::fs::write(tree.path().join("first.txt"), "first\n")?;
    let ctx = json!({"execution_id":e,"ticket_key":"TEST-001","row_version":3,"state":"in_progress","assigned_to_caller":true,"ticket_id":o.ticket,"snapshot_id":o.snapshot,"device_id":b.device,"context":{"leaf":true,"ready":true,"dependencies":[],"repository":{"canonical_url":remote,"integration_branch":"main"},"ticket":{"project_id":b.project,"id":o.ticket,"title":"fixture","type":"code","target_branch":"main","work_branch":branch,"definition":{"acceptance":[{"id":"AC-1"}]}}}});
    let answer = json!({"passed":true,"state":"done","summary":"已完成 first.txt","files":["first.txt"],"evidence":{"AC-1":"verified first"}});
    let wrapped = format!("开发完成。\n```json\n{answer}\n```");
    let (stored, _, _) = accept_development_answer(&wrapped, 1, 0, "Codex")?;
    let mut info = json!({"version":3,"answer":stored,"summary":"result","branch":branch});
    info["packet"] = draft_with(
        &b,
        &tree,
        &ctx,
        &info,
        |_| Ok(()),
        &|| true,
        |image, args, cwd, input| {
            assert!(!args.iter().any(|a| a.contains('"')));
            if image == GIT {
                let head = git(tree.path(), &["rev-parse", "HEAD"])?;
                assert_eq!(git(cwd, &["show", &format!("{head}:first.txt")])?, "first");
                assert!(args.contains(&"--force-with-lease=refs/heads/codex/test:"));
                return Ok(vec![]);
            }
            assert_eq!(image, GH);
            if args.iter().any(|a| a.contains("pulls?")) {
                return Ok(b"[]".to_vec());
            }
            if input.is_empty() {
                return Ok(serde_json::to_vec(&json!({"id":1}))?);
            }
            assert_eq!(serde_json::from_slice::<Value>(input)?["draft"], true);
            Ok(serde_json::to_vec(
                &json!({"number":42,"draft":true,"base":{"ref":"main"},"head":{"sha":git(tree.path(),&["rev-parse","HEAD"])?,"repo":{"id":1}}}),
            )?)
        },
    )?;
    let head = field(&info["packet"], "head")?;
    let mut saved = tree.checkpoint();
    saved["head"] = json!(head);
    let mut retry = info.clone();
    retry["publishHead"] = json!(head);
    drop(tree);
    let restored = TaskTree::reopen_mobile(&state, &b.repo, &saved, &|| true)?;
    let receipt = draft_with(
        &b,
        &restored,
        &ctx,
        &retry,
        |_| panic!("second commit"),
        &|| true,
        |image, args, _, input| {
            assert_eq!(image, GH, "second push");
            assert!(input.is_empty(), "second PR");
            let body = if args[3].contains("matching-refs") {
                json!([{"ref":format!("refs/heads/{branch}"),"object":{"sha":head}}])
            } else if args[3].contains("pulls?") {
                json!([{"number":42,"draft":true,"state":"open","base":{"ref":"main"},"head":{"sha":head,"ref":branch,"repo":{"id":1}}}])
            } else {
                json!({"id":1})
            };
            Ok(serde_json::to_vec(&body)?)
        },
    )?;
    assert_eq!(receipt["url"], info["packet"]["url"]);
    let pr = |state| crate::review::RemoteEvidence {
        state,
        target: "main".into(),
        source: branch.into(),
        source_id: 1,
        repo_id: 1,
        head: head.into(),
        merge: Some(base.clone()),
        included: Some(true),
        checks: Some(1),
        ticket: None,
        hub_ticket: None,
        binding: None,
    };
    assert!(!b.close_merged(&o, &e, &info, pr("draft"), |_, _| panic!())?);
    let mut changed = pr("merged");
    changed.head = base.clone();
    assert!(
        b.close_merged(&o, &e, &info, changed, |_, _| panic!())
            .is_err()
    );
    let closed = std::cell::Cell::new(false);
    let query = |op: &str, data: Value| -> Result<Value> {
        Ok(match op {
            "context" if closed.get() => json!({"ticket_id":o.ticket,"state":"done"}),
            "context" => ctx.clone(),
            "manage" => json!({"context":{"Revision":1}}),
            "complete" => {
                assert!(!closed.replace(true));
                assert_eq!(data["merges"][0]["head"], head);
                assert_eq!(data["execution_id"], e);
                json!({"state":"done"})
            }
            "evidence" => {
                json!({"evidence":{"Outcomes":[{"Merges":[{"pr":42,"head":head,"result":base}],"Evidence":answer["evidence"]}]}})
            }
            _ => panic!(),
        })
    };
    assert!(b.close_merged(&o, &e, &info, pr("merged"), query)?);
    assert!(b.close_merged(&o, &e, &info, pr("merged"), query)?);
    Ok(())
}
