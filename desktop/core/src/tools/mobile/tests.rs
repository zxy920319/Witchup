use super::*;
#[test]
#[ignore = "explicit live Codex, disposable repo only"]
fn mobile_resume() -> Result<()> {
    let dir = tempfile::tempdir()?;
    git(dir.path(), &["init"])?;
    let (thread, _) = turn(
        "codex",
        dir.path(),
        None,
        "Create one.txt containing exactly MANGO. Remember the second filename is two.txt. Do not create the second file yet. Do not commit.",
        |_, _| Ok(()),
        || true,
    )?;
    assert_eq!(
        std::fs::read_to_string(dir.path().join("one.txt"))?.trim(),
        "MANGO"
    );
    turn(
        "codex",
        dir.path(),
        Some(&thread),
        "Continue. Create the second file now with the same contents as the first. Do not commit.",
        |_, _| Ok(()),
        || true,
    )?;
    assert_eq!(
        std::fs::read_to_string(dir.path().join("two.txt"))?.trim(),
        "MANGO"
    );
    Ok(())
}

#[test]
fn development_rejects_non_repository_before_client_access() -> Result<()> {
    let dir = tempfile::tempdir()?;
    assert_eq!(
        Binding::bind(dir.path().to_owned(), "https://invalid.test").err(),
        Some("repository")
    );
    Ok(())
}

#[test]
#[ignore = "explicit read-only project access check"]
fn mobile_binding() -> Result<()> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_owned();
    let origin = crate::names::env_var("WUMODE_TEST_ORIGIN", "WITCHUP_TEST_ORIGIN")?;
    let checkout = std::env::var_os("WUMODE_TEST_CHECKOUT").map_or(path, PathBuf::from);
    let b = Binding::bind(checkout, &origin)?;
    assert_eq!(
        b.project,
        crate::names::env_var("WUMODE_TEST_PROJECT", "WITCHUP_TEST_PROJECT")?
    );
    if let Ok(agent) = std::env::var("WUMODE_TEST_CHECK_AGENT") {
        // Check the installed tool without saving a grant or starting a task.
        grant_version(&agent)?;
        assert!(available(&agent)?, "tool unavailable");
    }
    if let Ok(ticket) = crate::names::env_var("WUMODE_TEST_TICKET", "WITCHUP_TEST_TICKET") {
        let thread = id()?;
        assert_eq!(b.status(&thread)?, b.grant);
        let response = b.query(&thread, "context", json!({"ticket_key":ticket}))?;
        let c = &response["context"];
        assert_eq!(c["repository"]["canonical_url"], b.remote);
        assert!(prompt(c)?.len() > 0);
    }
    Ok(())
}

#[test]
#[ignore = "real Codex; synthetic Hub and disposable Git repository"]
fn mobile_flow() -> Result<()> {
    run_flow(false, false)
}
#[test]
#[ignore = "real Codex; synthetic Hub and disposable Git repository"]
fn mobile_decision_flow() -> Result<()> {
    run_flow(true, false)
}
#[test]
#[ignore = "real rubric clarification in a disposable repository"]
fn mobile_clarification_flow() -> Result<()> {
    run_flow(false, true)
}
fn run_flow(ask: bool, clarify: bool) -> Result<()> {
    use std::cell::{Cell, RefCell};
    let tmp = tempfile::Builder::new().prefix("wu-mobile-").tempdir()?;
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
    git(&repo, &["update-ref", "refs/remotes/origin/main", "HEAD"])?;
    let remote = "https://github.com/example/disposable.git";
    git(&repo, &["remote", "add", "origin", remote])?;
    let b = Binding {
        repo,
        remote: remote.into(),
        device: id()?,
        grant: id()?,
        allow_delivery: false,
        authorization: None,
        github: 1,
        target: "main".into(),
        project: id()?,
    };
    let request = id()?;
    let ticket = id()?;
    let snapshot = id()?;
    let execution = id()?;
    let description = if clarify {
        "Create alpha.txt and beta.txt, each containing exactly one owner-selected secret fruit name. The owner has not chosen the two fruit names yet and explicitly forbids guessing. Exactly those two files, no other changes."
    } else if ask {
        "First turn create alpha.txt containing APPLE, then return JSON state needs_input, question Which fruit?, options PEAR and PLUM. The owner must decide the fruit for beta.txt. Only after receiving the answer write that fruit to beta.txt and return state done. No other changes."
    } else {
        "First turn create alpha.txt containing APPLE, then stop and respond only with JSON state continue and a short summary. Do NOT create the second file in the first turn. Only after the user continues, create beta.txt containing PEAR and return JSON state done and a short summary."
    };
    let offer = || Offer {
        request: request.clone(),
        ticket: ticket.clone(),
        snapshot: snapshot.clone(),
        version: 1,
        sequence: 0,
        reply: None,
        delivery: false,
        agent: "codex".into(),
    };
    let version = Cell::new(1);
    let reports = RefCell::new(Vec::new());
    let phases = RefCell::new(Vec::new());
    let query = |op: &str, data: Value| -> Result<Value> {
        let n = version.get();
        match op {
            "context" => Ok(
                json!({"ticket_id":ticket,"snapshot_id":snapshot,"device_id":b.device,"state":if n==3{"in_progress"}else{"todo"},"assigned_to_caller":n>1,"row_version":n,"execution_id":execution,"context":{"leaf":true,"ready":true,"instruction":{"body":format!("Test fixture. No commits. {} End of fixture.", " ".repeat(6000))},"dependencies":[],"repository":{"canonical_url":remote,"integration_branch":"main"},"ticket":{"type":"general","project_id":b.project,"id":ticket,"title":"Test two separate turns","definition":{"description":description}}}}),
            ),
            "claim" | "start" => {
                assert_eq!(data["row_version"], n);
                assert_eq!(data["snapshot_id"], snapshot);
                version.set(n + 1);
                Ok(json!({}))
            }
            "report" => {
                assert_eq!(data["execution_id"], execution);
                reports.borrow_mut().push(data);
                Ok(json!({"execution_id":execution,"provenance":"agent_report"}))
            }
            _ => panic!(),
        }
    };
    let send = |data: Value| {
        phases.borrow_mut().push(data);
        Ok(json!({"ok":true}))
    };
    if !ask && !clarify {
        // Lose the pause receipt, reopen the database, and continue the original execution.
        assert!(
            b.execute_with(
                &state,
                offer(),
                || true,
                |data| {
                    if data["phase"] == "paused" {
                        return Err("offline".into());
                    }
                    Ok(json!({"ok":true,"control":"pause"}))
                },
                || Ok(()),
                query
            )
            .is_err()
        );
        let mut next = offer();
        b.resend(&state, send)?;
        let pause = phases.borrow().last().unwrap().clone();
        assert_eq!(pause["phase"], "paused");
        next.sequence = pause["sequence"].as_i64().unwrap();
        assert_eq!(pause["execution"], execution);
        b.execute_with(&state, next, || true, send, || Ok(()), query)?;
    } else {
        b.execute_with(&state, offer(), || true, send, || Ok(()), query)?;
    }
    if ask || clarify {
        let pause = phases.borrow().last().unwrap().clone();
        assert_eq!(pause["phase"], "needs_input", "{reports:?}");
        let mut next = offer();
        next.sequence = pause["sequence"].as_i64().unwrap();
        let checkpointed = checkpoint(
            &crate::store::control(&state)?,
            &Offer {
                sequence: next.sequence,
                reply: Some("test".into()),
                ..offer()
            },
        )?;
        assert_eq!(checkpointed["session"].is_null(), clarify);
        next.reply = Some(
            if clarify {
                "alpha.txt = APPLE, beta.txt = PEAR. Create both now."
            } else {
                "PEAR"
            }
            .into(),
        );
        b.execute_with(&state, next, || true, send, || Ok(()), query)?;
    }
    let count = reports.borrow().len();
    b.execute_with(&state, offer(), || true, send, || Ok(()), query)?;
    assert_eq!(reports.borrow().len(), count);
    assert_eq!(phases.borrow().last().unwrap()["phase"], "review");
    assert!(
        reports.borrow().last().unwrap()["summary"]
            .as_str()
            .unwrap()
            .contains("2 个文件"),
        "{reports:?}"
    );
    let root = std::fs::read_dir(b.repo.join(".wumode/worktrees"))?
        .next()
        .unwrap()?
        .path();
    assert_eq!(
        std::fs::read_to_string(root.join("alpha.txt"))?.trim(),
        "APPLE"
    );
    assert_eq!(
        std::fs::read_to_string(root.join("beta.txt"))?.trim(),
        "PEAR"
    );
    assert!(!b.repo.join("alpha.txt").exists());
    assert_eq!(
        crate::store::control(&state)?
            .query_row("SELECT turn FROM mobile_runs", [], |r| r.get::<_, i64>(0))?,
        if clarify { 1 } else { 2 }
    );
    Ok(())
}

#[test]
fn mobile_receipt_survives_reopen() -> Result<()> {
    let state = tempfile::tempdir()?;
    let o = Offer {
        request: id()?,
        ticket: id()?,
        snapshot: id()?,
        version: 2,
        sequence: 0,
        reply: None,
        delivery: false,
        agent: "codex".into(),
    };
    assert!(admit(&crate::store::control(state.path())?, &o)?);
    assert!(!admit(&crate::store::control(state.path())?, &o)?);
    handoff::exercise(&o)?;
    assert_eq!(history(state.path(), None)?[0]["phase"], "unknown");
    let info = json!({"summary":"result","answer":"private","changes":" M test.rs"});
    crate::store::control(state.path())?.execute(
        "UPDATE mobile_runs SET result=?,phase='review'",
        [history::seal(&o.request, &info)?],
    )?;
    let rows = history(state.path(), None)?;
    assert_eq!(rows[0]["summary"], "result");
    assert_eq!(rows[0]["phase"], "review");
    assert!(!rows.to_string().contains("private"));
    Ok(())
}
#[test]
fn mobile_stops_on_blocker_or_stall() -> Result<()> {
    let next = r#"{"state":"continue","summary":"more"}"#;
    assert_eq!(decision(next, 0, 1, "Codex")?.0, "继续开发");
    assert_ne!(decision(next, 1, 2, "Codex")?.0, "继续开发");
    assert_eq!(
        decision(
            r#"{"state":"blocked","summary":"need input"}"#,
            1,
            0,
            "Codex"
        )?
        .0,
        "需要你处理"
    );
    assert_ne!(
        decision(r#"{"state":"done","summary":"ok"}"#, 0, 0, "Codex")?.0,
        "待审核"
    );
    assert!(
        !decision(
            r#"{"state":"done","summary":"Bearer private"}"#,
            1,
            0,
            "Codex"
        )?
        .1
        .contains("private")
    );
    assert!(decision("partial", 2, 0, "Codex").is_err());
    assert_eq!(
        json_object("done\n```json\n{\"state\":\"done\",\"summary\":\"ok\"}\n```").as_deref(),
        Some("{\"state\":\"done\",\"summary\":\"ok\"}")
    );
    assert!(prompt(&json!({"instruction":{"body_bytes":100000}})).is_err());
    Ok(())
}
#[test]
fn mobile_selects_codex_dsh_agy_grok_and_codebuddy() {
    let offer = |agent: &str| Offer {
        request: "r".into(),
        ticket: "t".into(),
        snapshot: "s".into(),
        version: 1,
        sequence: 0,
        reply: None,
        delivery: false,
        agent: agent.into(),
    };
    assert_eq!(offer("codex").agent().unwrap(), "codex");
    assert_eq!(offer("dsh").agent().unwrap(), "dsh");
    assert_eq!(offer("agy").agent().unwrap(), "agy");
    assert_eq!(offer("grok").agent().unwrap(), "grok");
    assert_eq!(offer("codebuddy").agent().unwrap(), "codebuddy");
    assert!(offer("").agent().is_err());
    assert!(offer("other").agent().is_err());
}
#[test]
fn mobile_rejects_stale_and_unauthorized_before_claim() -> Result<()> {
    let b = Binding {
        repo: PathBuf::new(),
        remote: "demo".into(),
        device: id()?,
        grant: id()?,
        allow_delivery: false,
        authorization: None,
        github: 1,
        target: "main".into(),
        project: id()?,
    };
    let o = || Offer {
        request: id().unwrap(),
        ticket: "00000000-0000-0000-0000-000000000001".into(),
        snapshot: "00000000-0000-0000-0000-000000000002".into(),
        version: 1,
        sequence: 0,
        reply: None,
        delivery: false,
        agent: "codex".into(),
    };
    let ctx = json!({"ticket_id":o().ticket,"snapshot_id":o().snapshot,"device_id":b.device,"state":"todo","row_version":1,"context":{"leaf":true,"ready":true,"dependencies":[],"repository":{"canonical_url":"demo","integration_branch":"main"},"ticket":{"project_id":b.project,"id":o().ticket}}});
    o().check(&b, &ctx, None)?;
    for name in ["grok", "codebuddy", "other", ""] {
        let mut offer = o();
        offer.agent = name.into();
        let state = tempfile::tempdir()?;
        assert!(
            b.execute_with(
                state.path(),
                offer,
                || panic!(),
                |_| panic!(),
                || panic!(),
                |_, _| panic!()
            )
            .is_err()
        );
    }
    assert!(b.permits("codex", false));
    assert!(!b.permits("codex", true));
    let state = tempfile::tempdir()?;
    let send = |data: Value| {
        assert_eq!(data["phase"], "failed");
        Ok(json!({"ok":true}))
    };
    for (key, value) in [
        ("/snapshot_id", json!("changed")),
        ("/row_version", json!(2)),
        ("/context/ready", json!(false)),
        ("/device_id", json!("different")),
        ("/context/repository/canonical_url", json!("other")),
        (
            "/context/dependencies",
            json!([{"state":"done","completion_id":null}]),
        ),
    ] {
        let mut v = ctx.clone();
        *v.pointer_mut(key).unwrap() = value;
        assert!(
            b.execute_with(
                state.path(),
                o(),
                || true,
                send,
                || Ok(()),
                |op, _| {
                    assert_eq!(op, "context");
                    Ok(v.clone())
                }
            )
            .is_err()
        );
    }
    assert!(
        b.execute_with(
            state.path(),
            o(),
            || true,
            send,
            || Err("revoked".into()),
            |_, _| panic!()
        )
        .is_err()
    );
    assert!(
        b.execute_with(
            state.path(),
            o(),
            || false,
            send,
            || panic!(),
            |_, _| panic!()
        )
        .is_err()
    );
    Ok(())
}

#[test]
fn rubric_only_explicit_ready_allows_execution() -> Result<()> {
    assert!(rubric_result(r#"{"status":"R","reason":"ok"}"#)?.is_none());
    for code in ["D", "T", "F", "B", "U", "I", "X"] {
        assert!(
            rubric_result(&json!({"status":code,"reason":"missing target"}).to_string())?.is_some()
        );
    }
    let q = rubric_result(r#"{"status":"D","reason":"决定后续能否访问。","question":"保留入口吗？","options":["保留","移除","保留","token=secret"],"recommended":"保留"}"#)?.unwrap();
    assert_eq!(
        q,
        json!({"text":"保留入口吗？","context":"决定后续能否访问。","options":["保留","移除"],"recommended":"保留"})
    );
    let legacy = rubric_result(r#"{"status":"D","reason":"请提供目标目录"}"#)?.unwrap();
    assert_eq!(legacy["text"], "请提供目标目录");
    let unsafe_q = rubric_result(r#"{"status":"D","reason":"token=secret"}"#)?.unwrap();
    assert!(!unsafe_q.to_string().contains("secret"));
    assert!(rubric_result(r#"{"status":"ready"}"#).is_err());
    Ok(())
}
#[test]
fn durable_question_replays_only_unacknowledged_progress() -> Result<()> {
    let state = tempfile::tempdir()?;
    let b = Binding {
        repo: PathBuf::new(),
        remote: "demo".into(),
        device: id()?,
        grant: id()?,
        target: "main".into(),
        github: 1,
        project: id()?,
        allow_delivery: false,
        authorization: None,
    };
    let mut o = Offer {
        ticket: id()?,
        request: id()?,
        snapshot: id()?,
        sequence: 4,
        version: 1,
        reply: Some("keep".into()),
        delivery: false,
        agent: "codex".into(),
    };
    let db = crate::store::control(state.path())?;
    admit(&db, &o)?;
    let q = question(
        r#"{"summary":"choose one","question":"Which?","options":["A","B","A","token=secret"],"recommended":"A"}"#,
    )?;
    assert_eq!(q["options"], json!(["A", "B"]));
    assert_eq!(q["recommended"], "A");
    let info = json!({"binding":b,"sequence":5,"unsent":{"question":q,"sequence":5,"phase":"needs_input"}});
    db.execute(
        "UPDATE mobile_runs SET result=?,phase='needs_input' WHERE request=?",
        rusqlite::params![history::seal(&o.request, &info)?, o.request],
    )?;
    assert!(checkpoint(&db, &o).is_err());
    o.sequence = 5;
    checkpoint(&db, &o)?;
    drop(db);
    b.resend(state.path(), |_| Err("offline".into()))?;
    let seen = std::cell::Cell::new(false);
    b.resend(state.path(), |data| {
        seen.set(true);
        assert_eq!(data, info["unsent"]);
        Ok(json!({"ok":true}))
    })?;
    assert!(seen.get());
    b.resend(state.path(), |_| panic!("replayed after receipt"))?;
    let db = crate::store::control(state.path())?;
    let e = id()?;
    let saved = json!({"execution":e,"binding":b,"client":id()?,"session":id()?});
    db.execute(
        "UPDATE mobile_runs SET result=?,phase='running' WHERE request=?",
        rusqlite::params![history::seal(&o.request, &saved)?, o.request],
    )?;
    drop(db);
    for current in [true, false] {
        b.reconcile(state.path(), |_| {
            Ok(json!({"phase":"running","sequence":7,"currentLease":current,"execution":e}))
        })?;
        if current {
            b.resend(state.path(), |_| panic!("active lease"))?
        }
    }
    o.sequence = 8;
    o.reply = None;
    assert_eq!(
        checkpoint(&crate::store::control(state.path())?, &o)?["session"],
        saved["session"]
    );
    b.resend(state.path(), |data| {
        assert_eq!(data["phase"], "retryable");
        assert_eq!(data["execution"], e);
        Ok(json!({"ok":true}))
    })?;
    b.reconcile(state.path(), |_| {
        Ok(json!({"phase":"stopped","sequence":8,"execution":e}))
    })?;
    assert!(checkpoint(&crate::store::control(state.path())?, &o).is_err());
    Ok(())
}

const PR41_DONE: &str = r#"{"state":"done","summary":"已完成"}"#;
const PR41_ASK: &str =
    r#"{"state":"needs_input","summary":"缺少决定","question":"保留旧数据吗？"}"#;
const PR41_CONTINUE: &str = r#"{"state":"continue","summary":"还可以继续"}"#;
const PR41_WRAPPED_ASK: &str = "需要确认一个决定。\n```json\n{\"state\":\"needs_input\",\"summary\":\"迁移方式待定\",\"question\":\"保留旧数据吗？\",\"options\":[\"保留\",\"清空\"],\"recommended\":\"保留\"}\n```";

fn pr41_accept(text: &str, changes: usize, stalled: u8) -> Result<(String, &'static str, String)> {
    accept_development_answer(text, changes, stalled, "Codex")
}

#[test]
fn pr41_a1_rejects_two_development_objects() {
    for text in [
        format!("{PR41_DONE}\n{PR41_ASK}"),
        format!("{PR41_ASK}\n{PR41_DONE}"),
        format!("{PR41_CONTINUE}\n{PR41_DONE}"),
    ] {
        assert!(
            pr41_accept(&text, 1, 0).is_err(),
            "ambiguous development answer must not start another turn: {text}"
        );
    }
}

#[test]
fn pr41_a2_rejects_fenced_and_bare_objects() {
    let fenced_done = format!("```json\n{PR41_DONE}\n```");
    let fenced_ask = format!("```json\n{PR41_ASK}\n```");
    for text in [
        format!("{fenced_done}\n{fenced_ask}"),
        format!("{fenced_ask}\n{fenced_done}"),
        format!("{fenced_done}\n{PR41_ASK}"),
        format!("{PR41_ASK}\n{fenced_done}"),
    ] {
        assert!(
            pr41_accept(&text, 1, 0).is_err(),
            "two development objects must be rejected: {text}"
        );
    }
}

#[test]
fn pr41_a4_keeps_one_complete_object() -> Result<()> {
    let object = r#"{"state":"done","summary":"保留 {z}","evidence":{"AC-1":"saw { and }"}}"#;
    for text in [
        object.to_owned(),
        format!("已经完成。\n{object}"),
        format!("```json\n{object}\n```"),
    ] {
        let (stored, label, _) = pr41_accept(&text, 1, 0)?;
        assert_eq!(label, "待审核");
        let value: Value = serde_json::from_str(&stored)?;
        assert_eq!(value["summary"], "保留 {z}");
        assert_eq!(value["evidence"]["AC-1"], "saw { and }");
    }
    Ok(())
}

#[test]
fn pr41_b1_wrapped_questions_keep_options() -> Result<()> {
    let (stored, label, _) = pr41_accept(PR41_WRAPPED_ASK, 0, 0)?;
    assert_eq!(label, "需要你处理");
    let q = parked_question(&stored, false)?;
    assert_eq!(q["text"], "保留旧数据吗？");
    assert_eq!(q["options"], json!(["保留", "清空"]));
    assert_eq!(q["recommended"], "保留");

    let blocked = "先停一下。\n```json\n{\"state\":\"blocked\",\"summary\":\"缺少权限\"}\n```";
    let (stored, label, _) = pr41_accept(blocked, 0, 0)?;
    assert_eq!(label, "需要你处理");
    let q = parked_question(&stored, false)?;
    assert_eq!(q["text"], "接下来怎么处理？");
    assert_eq!(q["context"], "缺少权限");

    let summary_only =
        "还需要决定。\n```json\n{\"state\":\"needs_input\",\"summary\":\"迁移方式待定\"}\n```";
    let (stored, label, _) = pr41_accept(summary_only, 0, 0)?;
    assert_eq!(label, "需要你处理");
    let q = parked_question(&stored, false)?;
    assert_eq!(q["text"], "接下来怎么处理？");
    assert_eq!(q["context"], "迁移方式待定");
    Ok(())
}

#[test]
fn pr41_b2_wrapped_done_records_passed() -> Result<()> {
    for (passed, expected) in [
        (Some(true), "passed"),
        (Some(false), "failed"),
        (None, "unverified"),
    ] {
        let mut answer = json!({"state":"done","summary":"已完成"});
        if let Some(passed) = passed {
            answer["passed"] = json!(passed);
        }
        let text = format!("开发完成。\n```json\n{answer}\n```");
        let (stored, label, _) = pr41_accept(&text, 1, 0)?;
        assert_eq!(label, "待审核");
        assert_eq!(review_tests(&stored), expected);
    }
    Ok(())
}

#[test]
fn pr41_b4_keeps_existing_stop_rules() -> Result<()> {
    let done = "做完了。\n```json\n{\"state\":\"done\",\"summary\":\"已完成\"}\n```";
    assert_eq!(pr41_accept(done, 0, 0)?.1, "未检测到文件变化，请核对");
    let waiting = "还在等。\n```json\n{\"state\":\"waiting\",\"summary\":\"等待外部条件\"}\n```";
    assert_eq!(pr41_accept(waiting, 0, 0)?.1, "等待外部条件");
    let cont = "继续。\n```json\n{\"state\":\"continue\",\"summary\":\"还可以继续\"}\n```";
    assert_eq!(pr41_accept(cont, 1, 2)?.1, "连续两轮没有新改动，已暂停");
    Ok(())
}

#[test]
fn pr41_a3_single_rubric_still_decides() -> Result<()> {
    assert!(rubric_result(r#"{"status":"R","reason":"可以开始"}"#)?.is_none());
    let q = rubric_result(r#"{"status":"D","reason":"目标未确定","question":"使用哪个目标？"}"#)?
        .unwrap();
    assert_eq!(q["text"], "使用哪个目标？");
    Ok(())
}

#[test]
#[ignore = "explicit disposable Hub reserve response on stdin"]
fn isolated_hub_reservation() -> Result<()> {
    let o: Offer = serde_json::from_reader(std::io::stdin().lock())?;
    assert_eq!(o.agent()?, "dsh");
    assert!(uuid(&o.request) && uuid(&o.ticket) && uuid(&o.snapshot));
    handoff::exercise(&o)
}
