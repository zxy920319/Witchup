use super::*;
use crate::Result as TestResult;
use std::io::Write;

#[test]
fn live_append_partial_reset_foreign_and_replacement() -> TestResult<()> {
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path();
    let path = dir.join("session.jsonl");
    fixture(&path, "parent")?;
    let mut f = File::options().append(true).open(&path)?;
    let (mut live, initial) = Tracking::start(dir, &path)?;
    assert_eq!(initial["totals"]["total"], 360);
    assert_eq!(live.status()["from"], 3);
    let event = |id: &str, n: u64| {
        json!({"type":"event_msg","payload":{"type":"token_count","info":{"response_id":id,"total_token_usage":{"input_tokens":n,"output_tokens":0,"cached_input_tokens":0,"reasoning_output_tokens":0}}}}).to_string()
    };
    writeln!(
        f,
        "{}",
        json!({"type":"response_item","payload":{"type":"function_call","name":"shell","call_id":"x"}})
    )?;
    let zero=json!({"type":"event_msg","payload":{"type":"token_count","info":{"response_id":"new","last_token_usage":{"input_tokens":0,"output_tokens":0,"cached_input_tokens":0,"reasoning_output_tokens":0}}}}).to_string();
    write!(f, "{}", &zero[..20])?;
    live.tick(dir)?;
    assert_eq!(live.status()["pending"], true);
    assert_eq!(live.status()["added"], Value::Null);
    writeln!(f, "{}", &zero[20..])?;
    live.tick(dir)?;
    assert_eq!(live.status()["added"], 0);
    writeln!(f, "{}", event("reset", 1))?;
    live.tick(dir)?;
    assert_eq!(live.status()["added"], Value::Null);
    let query = json!({"action":"read","session":initial["session"]});
    let observed = execute(dir, &query, None)?;
    let rebuilt = parse::read(open(&path)?, None)?;
    assert_eq!(observed["totals"], view(&rebuilt)["totals"]);
    assert_eq!(observed["warnings"], rebuilt["warnings"]);
    writeln!(
        f,
        "{}",
        json!({"type":"session_meta","payload":{"id":"child"}})
    )?;
    writeln!(f, "{}", event("child", 1234))?;
    assert!(live.tick(dir).is_err());
    assert_eq!(execute(dir, &query, None)?, observed);
    drop(f);
    fixture(&path, "parent")?;
    let (mut track, original) = Tracking::start(dir, &path)?;
    std::fs::rename(&path, dir.join("old.jsonl"))?;
    fixture(&path, "replaced")?;
    assert!(track.tick(dir).is_err());
    assert_eq!(execute(dir, &query, None)?, original);
    let (mut other, _) = Tracking::start(dir, &path)?;
    fixture(&path, "overwrite")?;
    assert!(other.tick(dir).is_err());
    Ok(())
}

pub(crate) fn fixture(path: &Path, id: &str) -> TestResult<()> {
    let mut f = File::create(path)?;
    writeln!(f, "{}", json!({"type":"session_meta","payload":{"id":id}}))?;
    for n in 1..=3 {
        writeln!(
            f,
            "{}",
            json!({"type":"turn_context","payload":{"turn_id":format!("turn{n}"),"model":"gpt-5"}})
        )?;
        writeln!(
            f,
            "{}",
            json!({"type":"event_msg","payload":{"type":"user_message","message":"secret text must not be stored"}})
        )?;
        writeln!(
            f,
            "{}",
            json!({"type":"event_msg","timestamp":format!("2026-03-21T11:00:0{n}Z"),"payload":{"type":"token_count","info":{"response_id":n.to_string(),"last_token_usage":{"input_tokens":100,"output_tokens":20,"cached_input_tokens":80,"reasoning_output_tokens":5}}}})
        )?;
    }
    Ok(())
}

#[test]
fn explicit_selection_rebuild_rotation_revoke_and_no_provider() -> TestResult<()> {
    let d = tempfile::tempdir()?;
    let path = d.path().join("chosen.jsonl");
    fixture(&path, "native-record-a")?;
    let run = |q: Value| execute(d.path(), &q, None);
    let load = |a: &str| execute(d.path(), &json!({"action":a}), Some(&path));
    assert!(run(json!({"action":"import","path":path})).is_err());
    assert!(run(json!({"action":"read","harness":"other"})).is_err());
    let mut s = load("import")?;
    assert_eq!(
        s["totals"],
        json!({"input":300,"cached":240,"uncached":60,"output":60,"reasoning":15,"total":360,"net":120})
    );
    for (n, title) in ["修复导入", "检查重复"].iter().enumerate() {
        let q = json!({"action":"correct","session":s["session"],"version":s["version"],"id":s["rows"][n]["id"],"category":"修复","issue":title});
        s = run(q.clone())?;
        assert!(run(q).is_err());
    }
    assert!(run(json!({"action":"analyze","session":s["session"],"version":s["version"],"endpoint":{"protocol":"compatible","port":9999},"model":"test"})).is_err());
    assert_eq!(run(json!({"action":"read"}))?, s);
    assert!(!s["preview"].to_string().contains("修复导入"));
    assert!(!s.to_string().contains("native-record-a") && !s.to_string().contains("secret text"));
    for action in ["import", "rebuild"] {
        let v = load(action)?;
        assert_eq!(v["rows"], s["rows"]);
        assert_eq!(v["rows"][2]["issue"], "未归类");
        assert_eq!(v["totals"], s["totals"]);
        s = v;
    }
    fixture(&path, "native-record-b")?;
    let b = load("import")?;
    assert_ne!(b["session"], s["session"]);
    assert_eq!(b["rows"][0]["issue"], "未归类");
    assert_eq!(run(json!({"action":"list"}))?.as_array().unwrap().len(), 2);
    run(json!({"action":"forget","session":s["session"],"version":s["version"]}))?;
    assert!(run(json!({"action":"read","session":s["session"]}))?.is_null());
    assert!(path.exists());
    Ok(())
}
