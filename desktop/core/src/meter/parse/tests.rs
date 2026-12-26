//! Every byte in these fixtures is synthetic. No external transcript is opened.
use super::*;
use serde_json::json;
use std::io::Write;

fn line(ty: &str, p: Value) -> String {
    format!(
        "{}\n",
        json!({"type":ty,"timestamp":"2026-04-04T20:01:02.321Z","payload":p})
    )
}
fn start(id: &str) -> String {
    line("session_meta", json!({"id":id,"cwd":"PRIVATE-WORKSPACE"}))
        + &line(
            "turn_context",
            json!({"turn_id":"private-turn-key","model":"gpt-5.3-codex"}),
        )
}
fn usage(n: u64) -> Value {
    json!({"input_tokens":100*n,"cached_input_tokens":80*n,
           "output_tokens":20*n,"reasoning_output_tokens":5*n,"total_tokens":120*n})
}
fn event(id: Option<&str>, last: Value, total: Value) -> String {
    line(
        "event_msg",
        json!({"type":"token_count","response_id":id,
         "info":{"last_token_usage":last,"total_token_usage":total}}),
    )
}
fn parse(input: &str, prior: Option<&Value>) -> Value {
    let mut f = tempfile::tempfile().unwrap();
    f.write_all(input.as_bytes()).unwrap();
    read(f, prior).unwrap()
}

#[test]
fn same_response_counts_once_across_native_replays_and_hook_summaries() {
    let once = event(Some("private-response-key"), usage(1), usage(1));
    let payload = start("private-session-key")
        + &once
        + &once
        + &line(
            "hook",
            json!({"type":"token_count","info":{
        "response_id":"private-response-key","last_token_usage":usage(1)}}),
        );
    let result = parse(&payload, None);
    assert_eq!(result["session"], hash("private-session-key"));
    assert_eq!(result["complete"], true, "{result}");
    assert_eq!(result["rows"].as_array().unwrap().len(), 1);
    let r = &result["rows"][0];
    for (field, expected) in [
        ("turn", 1),
        ("input", 100),
        ("cached", 80),
        ("output", 20),
        ("reasoning", 5),
        ("total", 120),
        ("uncached", 20),
        ("net", 40),
    ] {
        assert_eq!(r[field], expected, "{field}");
    }
    assert_eq!(r["model"], "gpt-5.3-codex");
    assert_eq!(r["at"], "2026-04-04T20:01:02.321Z");
    assert!(!result.to_string().to_lowercase().contains("private"));
    let other = parse(&(start("other-session") + &once), None);
    assert_ne!(other["rows"][0]["id"], r["id"]);
}

#[test]
fn verified_append_partial_line_repair_and_rotation_equal_a_rebuild() {
    let first = event(None, usage(1), usage(1));
    let prefix = start("s1") + &first + &first;
    let a = parse(&prefix, None);
    assert_eq!(a["rows"].as_array().unwrap().len(), 1);
    assert_eq!(a, parse(&prefix, Some(&a)));
    let next = event(None, Value::Null, usage(2));
    let mut buf = prefix + &next[..next.len() / 2];
    let b = parse(&buf, Some(&a));
    assert_eq!(b["complete"], false);
    assert!(b["warnings"].to_string().contains("截断"));
    assert_eq!(b["rows"], a["rows"]);
    buf.push_str(&next[next.len() / 2..]);
    let c = parse(&buf, Some(&b));
    assert_eq!(c, parse(&buf, None));
    assert_eq!(c["complete"], true, "{c}");
    assert_eq!(c["rows"][1]["net"], 40);
    let rewritten = buf.replace("s1", "s2");
    let d = parse(&rewritten, Some(&c));
    assert_eq!(d, parse(&rewritten, None));
    assert_ne!(d["session"], c["session"]);
    let shorter = start("s2") + &first;
    assert_eq!(parse(&shorter, Some(&d)), parse(&shorter, None));
    assert_eq!(
        parse(&shorter, Some(&parse(shorter.trim_end(), None))),
        parse(&shorter, None)
    );
}

#[test]
fn unknown_fields_invalid_totals_resets_and_bad_lines_are_not_zero() {
    let mut missing = usage(1);
    missing
        .as_object_mut()
        .unwrap()
        .remove("cached_input_tokens");
    let mut invalid = usage(1);
    invalid["total_tokens"] = json!(125);
    let s = start("s")
        + &event(Some("r1"), missing, Value::Null)
        + &event(Some("r2"), invalid, Value::Null)
        + "bad line\n"
        + &event(None, Value::Null, usage(3))
        + &event(None, Value::Null, usage(1));
    let result = parse(&s, None);
    assert_eq!(result["complete"], false);
    let warnings = result["warnings"].to_string();
    for token in ["缺失", "冲突", "损坏", "重置"] {
        assert!(warnings.contains(token), "{result}");
    }
    let rows = &result["rows"];
    assert_eq!(rows[0]["total"], 120);
    assert!(rows[0]["net"].is_null());
    assert!(rows[1]["total"].is_null());
    assert!(rows[3]["total"].is_null());
    let conflict = parse(
        &(start("s")
            + &event(Some("r"), usage(1), Value::Null)
            + &event(Some("r"), usage(2), Value::Null)),
        None,
    );
    assert_eq!(conflict["rows"].as_array().unwrap().len(), 1);
    assert!(conflict["rows"][0]["net"].is_null());
    assert!(conflict["warnings"].to_string().contains("冲突"));
    let no_key = parse(&(start("s") + &event(None, usage(1), Value::Null)), None);
    assert!(no_key["rows"][0]["total"].is_null());
}

#[test]
fn turn_buckets_and_repeated_tools_survive_an_append_without_preserving_text() {
    let s = start("s")
        + &event(Some("a"), usage(1), Value::Null)
        + &line(
            "event_msg",
            json!({"type":"user_message","message":"private prompt"}),
        )
        + &line(
            "turn_context",
            json!({"turn_id":"private-second","model":"private deployment"}),
        )
        + &line(
            "response_item",
            json!({"type":"function_call","name":"read_file","call_id":"private-1","arguments":"private args"}),
        )
        + &line(
            "response_item",
            json!({"type":"function_call","name":"read_file","call_id":"private-2"}),
        );
    let a = parse(&s, None);
    let buf = s
        + &line(
            "response_item",
            json!({"type":"function_call_output","call_id":"private-1","status":"failed","output":"private output"}),
        )
        + &line(
            "event_msg",
            json!({"type":"exec_command_end","call_id":"private-1","exit_code":1}),
        )
        + &event(Some("b"), usage(1), usage(2));
    let result = parse(&buf, Some(&a));
    assert_eq!(result, parse(&buf, None));
    let row = &result["rows"][1];
    assert_eq!(row["turn"], 2, "{result}");
    assert_eq!(row["tools"], json!(["read", "read"]));
    assert_eq!(row["failures"], 1);
    assert_eq!(row["model"], "未知");
    assert!(!result.to_string().to_lowercase().contains("private"));
}

#[test]
fn oversized_input_is_skipped_without_losing_the_next_native_record() {
    let buf = start("session")
        + &"z".repeat(MAX_LINE as usize + 12)
        + "\n"
        + &event(None, usage(1), usage(1));
    let out = parse(&buf, None);
    assert_eq!(out["complete"], false);
    assert_eq!(out["rows"][0]["net"], 40);
    assert_eq!(out, parse(&buf, Some(&out)));
}
