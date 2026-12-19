//! Protocol fixtures only. No package, login, lease or process entry point.
use super::{Outcome, Tool, Value};

fn identifier(x: &Value) -> Option<&str> {
    x.as_str().filter(|s| {
        !s.is_empty()
            && s.len() <= 128
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
    })
}

pub(super) fn replay(
    tool: Tool,
    data: &str,
    code: u32,
    mut accept: impl FnMut(&str) -> bool,
    mut session: impl FnMut(&str),
) -> Outcome {
    use Outcome::*;
    let mut id = String::new();
    let mut message = String::new();
    let mut text = String::new();
    let mut finished = false;
    let mut user = false;
    let mut streaming = false;
    for (n, line) in data.lines().enumerate() {
        if n >= 2048 || line.len() > 32768 {
            return Oversized;
        }
        if finished {
            return Unknown;
        }
        if crate::unique::check(line.as_bytes()).is_err() {
            return Malformed;
        }
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            return Malformed;
        };
        if v.get("truncated").is_some_and(|x| x != false) {
            return Partial;
        }
        if !v["error"].is_null() {
            return Error;
        }
        let Some(kind) = v["type"].as_str() else {
            return Malformed;
        };
        if matches!(kind, "tool_use" | "tool_result" | "permission_request") {
            return ToolEvent;
        }
        let field = if tool == Tool::OpenCode {
            "sessionID"
        } else {
            "session_id"
        };
        if n == 0 {
            let Some(first) = identifier(&v[field]) else {
                return Malformed;
            };
            id = first.to_owned();
        } else if v.get(field).is_some_and(|value| value != &id) {
            return Unknown;
        }
        let p = &v["part"];
        if tool == Tool::OpenCode {
            if v[field] != id || p[field] != id {
                return Unknown;
            }
            let Some(mid) = identifier(&p["messageID"]) else {
                return Malformed;
            };
            if n == 0 {
                message = mid.into()
            } else if mid != message {
                return Unknown;
            }
        }
        match (tool, n, kind) {
            (Tool::Claude, 0, "result") => {
                if v["subtype"] != "success"
                    || v["is_error"] != false
                    || v["num_turns"] != 1
                    || v["stop_reason"] != "end_turn"
                    || !v["permission_denials"]
                        .as_array()
                        .is_some_and(Vec::is_empty)
                {
                    return Denied;
                }
                let Some(answer) = v["result"].as_str() else {
                    return Malformed;
                };
                text.push_str(answer);
                finished = true;
            }
            (Tool::Gemini, 0, "init") => {}
            (Tool::Gemini, 1.., "message") => {
                let Some(part) = v["content"].as_str() else {
                    return Malformed;
                };
                match v["role"].as_str() {
                    Some("user") if !user && n == 1 => user = true,
                    Some("assistant") if text.is_empty() || (streaming && v["delta"] == true) => {
                        streaming = v["delta"] == true;
                        text.push_str(part);
                    }
                    _ => return Unknown,
                }
            }
            (Tool::Gemini, 1.., "result") => {
                if v["status"] != "success" || v["stats"]["tool_calls"] != 0 {
                    return Denied;
                }
                finished = true;
            }
            (Tool::OpenCode, 0, "step_start") if p["type"] == "step-start" => {}
            (Tool::OpenCode, 1, "text") if p["type"] == "text" => {
                let Some(answer) = p["text"].as_str() else {
                    return Malformed;
                };
                text.push_str(answer);
            }
            (Tool::OpenCode, 2, "step_finish") if p["type"] == "step-finish" => {
                if p["reason"] != "stop" {
                    return Denied;
                }
                finished = true;
            }
            _ => return Unknown,
        }
        if text.len() > 32768 {
            return Oversized;
        }
    }
    if code != 0 {
        return ExitFailure;
    }
    if !finished || text.is_empty() {
        return Partial;
    }
    if !accept(&text) {
        return WrongAnswer;
    }
    session(&id);
    Proposal
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_complete_matching_no_tool_turn_can_return_an_answer() {
        let samples = [
            (
                Tool::Claude,
                r#"{"type":"result","subtype":"success","num_turns":1,"permission_denials":[],"session_id":"local","stop_reason":"end_turn","is_error":false,"result":"42"}"#,
                "end_turn",
                "refusal",
            ),
            (
                Tool::Gemini,
                r#"{"type":"init","session_id":"local"}
{"type":"message","role":"assistant","content":"4","delta":true}
{"type":"message","role":"assistant","content":"2","delta":true}
{"type":"result","status":"success","stats":{"tool_calls":0}}"#,
                "success",
                "error",
            ),
            (
                Tool::OpenCode,
                r#"{"type":"step_start","sessionID":"local","part":{"type":"step-start","sessionID":"local","messageID":"m"}}
{"type":"text","sessionID":"local","part":{"type":"text","sessionID":"local","messageID":"m","text":"42"}}
{"type":"step_finish","sessionID":"local","part":{"type":"step-finish","sessionID":"local","messageID":"m","reason":"stop"}}"#,
                "stop",
                "length",
            ),
        ];
        for (t, s, good, bad) in samples {
            let run = |data: &str, code| {
                let mut linked = false;
                let status = super::super::assess_turn(
                    t,
                    data.as_bytes(),
                    code,
                    |v| v == "42",
                    |id| linked = id == "local",
                );
                assert_eq!(linked, status == Outcome::Proposal);
                status
            };
            let full = format!("{s}\n");
            assert_eq!(run(&full, 0), Outcome::Proposal);
            assert_eq!(run(&full, 1), Outcome::ExitFailure);
            assert_eq!(run(s, 0), Outcome::Partial);
            assert_eq!(run(&full.replace(good, bad), 0), Outcome::Denied);
            assert_ne!(run(&full.replacen("local", "", 1), 0), Outcome::Proposal);
            assert_ne!(
                run(&full.replace("\"2\"", "\"8\"").replace("42", "48"), 0),
                Outcome::Proposal
            );
            assert_eq!(run(&full.repeat(2), 0), Outcome::Unknown);
            if t == Tool::Gemini {
                assert_eq!(
                    run(&full.replace("\"message\"", "\"tool_use\""), 0),
                    Outcome::ToolEvent
                );
                assert_eq!(
                    run(
                        &full.replace("\"stats\"", r#""session_id":"other","stats""#),
                        0
                    ),
                    Outcome::Unknown
                );
            }
            if t == Tool::OpenCode {
                assert_eq!(
                    run(&full.replacen("local", "other", 1), 0),
                    Outcome::Unknown
                );
            }
        }
    }
}
