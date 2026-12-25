//! Parse bounded one-shot records. Parsing never authorizes launch. All text stays private.
//! A tool event is outside this fixture's grant even if it succeeded.
mod other;
use super::Tool;
use serde_json::Value;

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Proposal,
    VerifiedSample,
    ProposalWithNotice,
    PolicyNotice,
    Denied,
    Waiting,
    ToolEvent,
    Error,
    Partial,
    Unknown,
    InvalidUtf8,
    Oversized,
    Malformed,
    ExitFailure,
    WrongAnswer,
}
const ANSWER: &str = "WUMODE_PROPOSAL_01";
const LEGACY_ANSWER: &str = "WITCHUP_PROPOSAL_01";
pub(super) fn counts(bytes: &[u8]) -> [usize; 6] {
    let mut totals = [0; 6];
    for line in bytes
        .split(|b| *b == b'\n')
        .filter(|v| !v.is_empty())
        .take(2048)
    {
        let Ok(v) = serde_json::from_slice::<Value>(line) else {
            totals[5] += 1;
            continue;
        };
        let i = match v["type"].as_str() {
            Some("thread.started" | "session" | "turn.started") => 0,
            Some("item.completed") if v["item"]["type"] == "agent_message" => 1,
            Some("item.completed") if v["item"]["type"] == "error" => 2,
            Some("turn.completed" | "final") => 3,
            Some("item.started" | "item.updated" | "tool_call" | "tool_result") => 4,
            _ => 5,
        };
        totals[i] += 1
    }
    totals
}
pub(super) fn assess(tool: Tool, bytes: &[u8], code: u32, structured: bool) -> Outcome {
    assess_message(tool, bytes, code, |s| {
        if !structured {
            return s == ANSWER || s == LEGACY_ANSWER;
        }
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct ProposalValue {
            count: u8,
        }
        serde_json::from_str::<ProposalValue>(s).is_ok_and(|p| p.count == 3)
    })
}
pub(super) fn assess_message(
    tool: Tool,
    bytes: &[u8],
    code: u32,
    accept: impl FnMut(&str) -> bool,
) -> Outcome {
    assess_turn(tool, bytes, code, accept, |_| {})
}
pub(super) fn assess_turn(
    tool: Tool,
    bytes: &[u8],
    code: u32,
    mut accept: impl FnMut(&str) -> bool,
    mut session: impl FnMut(&str),
) -> Outcome {
    use Outcome::*;
    if bytes.len() > 1024 * 1024 {
        return Oversized;
    }
    if bytes.last() != Some(&b'\n') {
        return Partial;
    }
    let Ok(data) = std::str::from_utf8(bytes) else {
        return InvalidUtf8;
    };
    if matches!(tool, Tool::Claude | Tool::Gemini | Tool::OpenCode) {
        return other::replay(tool, data, code, accept, session);
    }
    let mut step = 0;
    let mut advisory = false;
    let mut id = String::new();
    for (n, line) in data.lines().enumerate() {
        if n >= 2048 || line.len() > 32768 {
            return Oversized;
        }
        if step == 4 {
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
        let field = if tool == Tool::Agy { "event" } else { "type" };
        let Some(kind) = v[field].as_str() else {
            return Malformed;
        };
        if tool == Tool::Codex && step != 0 && v.get("thread_id").is_some_and(|x| x != &id) {
            return Unknown;
        }
        match (tool, step, kind) {
            (Tool::Codex, _, "item.completed") if v["item"]["type"] == "error" => {
                // This release also uses error *items* for configuration and
                // deprecation notices. Never accept them as clean evidence.
                let Some(message) = v["item"]["message"].as_str() else {
                    return Malformed;
                };
                let lower = message.to_ascii_lowercase();
                if ["sandbox", "denied", "permission", "policy", "failed to"]
                    .iter()
                    .any(|s| lower.contains(s))
                {
                    return PolicyNotice;
                }
                advisory = true;
            }
            (_, _, "error" | "turn.failed") => return Error,
            (_, _, "approval_request") => return Waiting,
            (_, _, "denied") => return Denied,
            (Tool::Agy, 1, "step_update") => {
                let u = &v["step_update"];
                if u["conversation_id"] != id {
                    return Unknown;
                }
                if !matches!(
                    u["step_type"].as_str(),
                    Some("user_input" | "agent_response")
                ) {
                    return ToolEvent;
                }
            }
            (Tool::Agy, 1, "result") => {
                let final_event = &v["result"];
                if final_event["conversation_id"] != id {
                    return Unknown;
                }
                if final_event["status"] != "SUCCESS"
                    || final_event.get("error").is_some()
                    || final_event["num_turns"] != 1
                {
                    return Denied;
                }
                if !final_event["response"].as_str().is_some_and(&mut accept) {
                    return WrongAnswer;
                }
                step = 4
            }
            (Tool::Agy, 0, "init")
            | (Tool::Codex, 0, "thread.started")
            | (Tool::Dsh, 0, "session") => {
                let field = if tool == Tool::Agy {
                    "conversation_id"
                } else if tool == Tool::Codex {
                    "thread_id"
                } else {
                    "sessionId"
                };
                let Some(s) = v[field].as_str() else {
                    return Malformed;
                };
                if s.is_empty()
                    || s.len() > 128
                    || !s
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
                {
                    return Malformed;
                }
                session(s);
                id = s.into();
                step = 1;
            }
            (Tool::Codex, 1, "turn.started") => step = 2,
            (Tool::Codex, 2, "item.completed") if v["item"]["type"] == "agent_message" => {
                let accepted = v["item"]["text"].as_str().is_some_and(&mut accept);
                if !accepted {
                    return WrongAnswer;
                }
                step = 3;
            }
            (Tool::Codex, 2, "item.completed") if v["item"]["type"] == "reasoning" => {}
            (Tool::Codex, 3, "turn.completed") if v["error"].is_null() => step = 4,
            (Tool::Codex, _, "item.started" | "item.completed" | "item.updated") => {
                return ToolEvent;
            }
            (Tool::Dsh, 1, "status" | "thinking" | "text") => {
                if v.get("sessionId").is_some_and(|x| x != &id) {
                    return Unknown;
                }
            }
            (Tool::Dsh, 1, "final") => {
                if v["sessionId"] != id {
                    return Unknown;
                }
                if v["reason"]["kind"] != "completed" {
                    return Denied;
                }
                if v.get("answer").is_some() || !v["text"].as_str().is_some_and(&mut accept) {
                    return WrongAnswer;
                }
                step = 4
            }
            (Tool::Dsh, _, "tool_call" | "tool_result") => return ToolEvent,
            _ => return Unknown,
        }
    }
    if code != 0 {
        ExitFailure
    } else if step == 4 && advisory {
        ProposalWithNotice
    } else if step == 4 {
        Proposal
    } else {
        Partial
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn assess(t: Tool, s: &[u8], code: u32) -> Outcome {
        super::assess(t, s, code, false)
    }
    #[test]
    fn native_schemas_require_clean_exit_and_unique_turn() {
        use Outcome::*;
        let codex = concat!(
            "{\"type\":\"thread.started\",\"thread_id\":\"local\"}\n",
            "{\"type\":\"turn.started\"}\n",
            "{\"type\":\"item.completed\",\"item\":{\"type\":\"agent_message\",\"text\":\"WUMODE_PROPOSAL_01\"}}\n",
            "{\"type\":\"turn.completed\"}\n"
        );
        let dsh = concat!(
            "{\"type\":\"session\",\"sessionId\":\"local\"}\n",
            "{\"type\":\"final\",\"sessionId\":\"local\",\"reason\":{\"kind\":\"completed\"},\"text\":\"WUMODE_PROPOSAL_01\"}\n"
        );
        let counter = codex.replace(ANSWER, r#"{\"count\":3}"#);
        assert_eq!(
            assess(Tool::Dsh, dsh.replace("text", "answer").as_bytes(), 0),
            WrongAnswer
        );
        let parse = |s: &str| super::assess(Tool::Codex, s.as_bytes(), 0, true);
        assert_eq!(parse(&counter), Proposal);
        assert_eq!(parse(&counter.replace(":3}", ":4}")), WrongAnswer);
        let notice = "{\"type\":\"item.completed\",\"item\":{\"type\":\"error\",\"message\":\"configuration notice\"}}\n";
        let stream = format!("{}{}{}", notice, notice, counter);
        assert_eq!(parse(&stream), ProposalWithNotice);
        assert_eq!(counts(stream.as_bytes()), [2, 1, 2, 1, 0, 0]);
        assert_eq!(
            parse(&stream.replace("configuration", "sandbox")),
            PolicyNotice
        );
        assert_eq!(parse(&counter.replace("turn.completed", "other")), Unknown);
        for (t, s) in [(Tool::Codex, codex), (Tool::Dsh, dsh)] {
            assert_eq!(assess(t, s.as_bytes(), 0), Proposal);
            assert_eq!(assess(t, s.as_bytes(), 1), ExitFailure);
            assert_eq!(assess(t, s.trim_end().as_bytes(), 0), Partial);
            assert_eq!(assess(t, s.repeat(2).as_bytes(), 0), Unknown);
            assert_eq!(
                assess(t, s.replace(ANSWER, "no").as_bytes(), 0),
                WrongAnswer
            );
            assert_eq!(assess(t, b"\xff\n", 0), InvalidUtf8);
            assert_eq!(assess(t, b"{\n", 0), Malformed);
            assert_eq!(
                assess(t, b"{\"type\":\"denied\",\"type\":\"error\"}\n", 0),
                Malformed
            );
            assert_eq!(assess(t, b"{\"type\":\"error\"}\n", 1), Error);
            assert_eq!(assess(t, b"{\"type\":\"approval_request\"}\n", 0), Waiting);
        }
        assert_eq!(
            assess(Tool::Dsh, dsh.replace("completed", "refused").as_bytes(), 0),
            Denied
        );
        assert_eq!(
            assess(Tool::Dsh, dsh.replacen("local", "other", 1).as_bytes(), 0),
            Unknown
        );
        assert_eq!(
            assess(
                Tool::Codex,
                codex
                    .replace("agent_message", "command_execution")
                    .as_bytes(),
                0
            ),
            ToolEvent
        );
    }
}
