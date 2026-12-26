//! One already-authorized Codex transcript. Only native counters are metered;
//! prompts, tool arguments, output text and raw identifiers never enter the cache.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeSet, HashMap},
    fs::File,
    io::{BufRead, BufReader, Read, Seek, SeekFrom},
};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

const VERSION: u32 = 1;
const MAX_LINE: u64 = 4 * 1024 * 1024;
const MAX_SAFE: u64 = (1 << 53) - 1;
const IO_ERROR: &str = "无法完整读取所选记录，请检查文件后重试";

fn hash(s: &str) -> String {
    format!("{:x}", Sha256::digest(s.as_bytes()))
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Count {
    input: Option<u64>,
    cached: Option<u64>,
    output: Option<u64>,
    reasoning: Option<u64>,
    total: Option<u64>,
}
fn add(a: Option<u64>, b: Option<u64>) -> Option<u64> {
    a?.checked_add(b?).filter(|n| *n <= MAX_SAFE)
}
fn sub(a: Option<u64>, b: Option<u64>) -> Option<u64> {
    a?.checked_sub(b?)
}

impl Count {
    fn parse(value: &Value) -> Self {
        let n = |key: &str| value[key].as_u64().filter(|n| *n <= MAX_SAFE);
        let mut c = Self {
            input: n("input_tokens"),
            cached: n("cached_input_tokens"),
            output: n("output_tokens"),
            reasoning: n("reasoning_output_tokens"),
            total: n("total_tokens"),
        };
        // Input and output can establish a missing total, never the inverse.
        if value["total_tokens"].is_null() {
            c.total = add(c.input, c.output);
        }
        c
    }
    fn invalid(&self) -> bool {
        let exceeds = |a: Option<u64>, b: Option<u64>| a.zip(b).is_some_and(|(x, y)| x > y);
        exceeds(self.cached, self.input)
            || exceeds(self.reasoning, self.output)
            || exceeds(self.input, self.total)
            || exceeds(self.output, self.total)
            || (self.input.is_some()
                && self.output.is_some()
                && (self.total.is_none() || self.total != add(self.input, self.output)))
    }
    fn complete(&self) -> bool {
        [
            self.input,
            self.cached,
            self.output,
            self.reasoning,
            self.total,
        ]
        .iter()
        .all(Option::is_some)
    }
    fn combine(self, b: Self, f: fn(Option<u64>, Option<u64>) -> Option<u64>) -> Self {
        Self {
            input: f(self.input, b.input),
            cached: f(self.cached, b.cached),
            output: f(self.output, b.output),
            reasoning: f(self.reasoning, b.reasoning),
            total: f(self.total, b.total),
        }
    }
    fn decreases(&self, old: Self) -> bool {
        let less = |a: Option<u64>, b: Option<u64>| a.zip(b).is_some_and(|(x, y)| x < y);
        less(self.input, old.input)
            || less(self.output, old.output)
            || less(self.total, old.total)
            || less(self.cached, old.cached)
            || less(self.reasoning, old.reasoning)
    }
    fn conflicts(&self, b: Self) -> bool {
        let differs = |a: Option<u64>, b: Option<u64>| a.zip(b).is_some_and(|(x, y)| x != y);
        differs(self.input, b.input)
            || differs(self.cached, b.cached)
            || differs(self.output, b.output)
            || differs(self.reasoning, b.reasoning)
            || differs(self.total, b.total)
    }
}

#[derive(Serialize, Deserialize)]
struct Row {
    id: String,
    turn: u64,
    at: String,
    model: String,
    #[serde(flatten)]
    usage: Count,
    uncached: Option<u64>,
    net: Option<u64>,
    tools: Vec<String>,
    failures: u64,
}

#[derive(Default, Serialize, Deserialize)]
struct Progress {
    version: u32,
    offset: u64,
    lines: u64,
    warnings: usize,
    // A valid final JSON object without a newline must be reparsed if extended.
    unterminated: bool,
    foreign: bool,
    #[serde(default)]
    mixed: bool,
    #[serde(default)]
    last_event: Option<String>,
    turns: HashMap<String, u64>,
    turn: u64,
    highest: u64,
    named_turn: bool,
    model: String,
    tools: Vec<String>,
    failures: u64,
    cumulative: Option<Count>,
    epoch: u64,
    last_row: Option<usize>,
    calls: BTreeSet<String>,
}
#[derive(Default, Serialize, Deserialize)]
struct Snapshot {
    session: Option<String>,
    rows: Vec<Row>,
    warnings: Vec<String>,
    complete: bool,
    #[serde(rename = "_state")]
    state: Progress,
    #[serde(rename = "_prefix")]
    prefix: String,
}

fn identifier(value: &Value) -> Option<&str> {
    value
        .as_str()
        .filter(|s| !s.trim().is_empty() && s.len() <= 1024)
}
fn model(s: &str) -> String {
    // Whitelist product names. Do not copy arbitrary model aliases, deployment
    // names, URLs or custom identifiers from an untrusted JSONL file.
    let mut parts = s.split('-');
    let first = parts.next().unwrap_or_default();
    if s.len() > 48 || !matches!(first, "gpt" | "o1" | "o3" | "o4" | "codex") {
        return "未知".into();
    }
    if parts.all(|p| {
        matches!(
            p,
            "mini" | "nano" | "codex" | "max" | "pro" | "spark" | "preview" | "oss" | "4o"
        ) || (!p.is_empty() && p.len() <= 5 && p.bytes().all(|b| b.is_ascii_digit() || b == b'.'))
    }) {
        s.to_owned()
    } else {
        "未知".into()
    }
}
fn category(name: &str) -> &'static str {
    match name {
        "exec_command" | "shell" | "shell_command" | "write_stdin" => "shell",
        "apply_patch" | "edit_file" | "write_file" => "edit",
        "read_file" | "view_image" | "list_dir" => "read",
        "web_search" | "web_search_call" | "grep_files" | "search" => "search",
        "spawn_agent" | "send_message" | "wait_agent" | "close_agent" => "agent",
        n if n.starts_with("mcp__") => "mcp",
        _ => "other",
    }
}

impl Snapshot {
    fn warn(&mut self, message: &str) {
        if self.warnings.len() < 64 {
            self.warnings
                .push(format!("第 {} 行 · {message}", self.state.lines));
        } else if self.warnings.len() == 64 {
            self.warnings.push("还有其他异常，统计不完整".into());
        }
    }

    fn set_turn(&mut self, id: Option<&str>, force: bool) {
        let s = &mut self.state;
        let next = if let Some(raw) = id {
            let key = hash(raw);
            if let Some(&known) = s.turns.get(&key) {
                known
            } else {
                if s.turn == 0 || s.named_turn || self.rows.last().is_some_and(|r| r.turn == s.turn)
                {
                    s.highest += 1;
                }
                s.turns.insert(key, s.highest);
                s.highest
            }
        } else if force || s.turn == 0 {
            s.highest += 1;
            s.highest
        } else {
            return;
        };
        s.named_turn = id.is_some();
        if s.turn != next {
            if s.turn > next {
                self.warn("轮次乱序，归属需复核");
            }
            let s = &mut self.state;
            s.turn = next;
            s.tools.clear();
            s.failures = 0;
            s.calls.clear();
        }
    }

    fn event(&mut self, event: &Value, seen: &mut HashMap<String, usize>) {
        let p = &event["payload"];
        let kind = event["type"].as_str().unwrap_or("");
        let ty = p["type"].as_str().unwrap_or("");
        if let Some(at) = event["timestamp"]
            .as_str()
            .filter(|v| v.len() <= 40 && OffsetDateTime::parse(v, &Rfc3339).is_ok())
        {
            self.state.last_event = Some(at.to_owned());
        }
        if kind == "session_meta" {
            let Some(id) = identifier(&p["id"]).or_else(|| identifier(&p["session_id"])) else {
                self.warn("会话标识缺失");
                self.state.foreign = true;
                self.state.mixed = true;
                return;
            };
            let key = hash(id);
            self.state.foreign = self.session.get_or_insert_with(|| key.clone()) != &key;
            if self.state.foreign {
                self.state.mixed = true;
                self.warn("文件混入其他会话，已跳过");
            }
            return;
        }
        if self.state.foreign {
            return;
        }
        let turn = identifier(&p["turn_id"]);
        match (kind, ty) {
            ("turn_context", _) | ("event_msg", "task_started" | "turn_started") => {
                let fresh = self.rows.last().is_some_and(|r| r.turn == self.state.turn);
                self.set_turn(turn, fresh && kind == "event_msg");
                if let Some(name) = p["model"].as_str() {
                    self.state.model = model(name);
                }
            }
            ("event_msg", "user_message") => {
                let fresh = self.rows.last().is_some_and(|r| r.turn == self.state.turn);
                self.set_turn(turn, fresh);
            }
            ("response_item", "function_call" | "custom_tool_call" | "web_search_call") => {
                let name = p["name"].as_str().unwrap_or(ty);
                let label = category(name);
                if identifier(&p["call_id"])
                    .is_none_or(|id| self.state.calls.insert(hash(&format!("tool:{id}"))))
                {
                    self.state.tools.push(label.into());
                }
            }
            ("response_item", "function_call_output" | "custom_tool_call_output") => {
                // Only explicit status/codes, never the content of a tool result.
                if (p["status"] == "failed"
                    || p["success"] == false
                    || p["exit_code"].as_i64().is_some_and(|v| v != 0)
                    || p["output"]["metadata"]["exit_code"]
                        .as_i64()
                        .is_some_and(|v| v != 0))
                    && identifier(&p["call_id"])
                        .is_none_or(|id| self.state.calls.insert(hash(&format!("failed:{id}"))))
                {
                    self.state.failures += 1;
                }
            }
            ("event_msg", "exec_command_end" | "patch_apply_end" | "mcp_tool_call_end") => {
                if (p["success"] == false
                    || p["exit_code"].as_i64().is_some_and(|v| v != 0)
                    || p["status"] == "failed")
                    && identifier(&p["call_id"])
                        .is_none_or(|id| self.state.calls.insert(hash(&format!("failed:{id}"))))
                {
                    self.state.failures += 1;
                }
            }
            ("event_msg", "token_count") => {
                if self.session.is_none() {
                    self.warn("缺少会话标识，无法去重");
                    return;
                }
                self.set_turn(turn, false);
                self.usage(event, seen);
            }
            // Hook summaries are not a second accounting source.
            _ => {}
        }
    }
    fn usage(&mut self, event: &Value, seen: &mut HashMap<String, usize>) {
        let p = &event["payload"];
        let info = &p["info"];
        let last = info["last_token_usage"]
            .as_object()
            .map(|_| Count::parse(&info["last_token_usage"]));
        let total = info["total_token_usage"]
            .as_object()
            .map(|_| Count::parse(&info["total_token_usage"]));
        if last.is_none() && total.is_none() {
            self.warn("缺少原生用量，未计入");
            return;
        }
        let response = [
            &info["response_id"],
            &p["response_id"],
            &event["response_id"],
            &info["request_id"],
            &p["request_id"],
        ]
        .into_iter()
        .find_map(identifier);
        let previous = self.state.cumulative;
        let equal = total.is_some() && total == previous;
        let session = self.session.as_deref().unwrap_or_default();
        let explicit = response.map(|id| hash(&format!("{session}:response:{id}")));
        if let Some(i) = explicit.as_ref().and_then(|id| seen.get(id)).copied() {
            if let Some(row) = self.rows.get_mut(i)
                && last.is_some_and(|c| row.usage.conflicts(c))
            {
                row.usage = Count::default();
                row.net = None;
                row.uncached = None;
                self.warn("同一响应计数冲突，已标为未知");
            }
            return;
        }
        // Codex can emit extra rate-limit updates with exactly the same usage.
        // Do not advance the tool bucket or synthesize another response.
        if equal
            && let Some(i) = self.state.last_row
            && let Some(row) = self.rows.get(i)
        {
            if explicit.is_some() && last.is_some_and(|c| c.total != Some(0)) {
                self.warn("不同响应共享同一累计位置，未重复计入");
            } else if last.is_some_and(|c| c.total != Some(0) && row.usage.conflicts(c)) {
                self.warn("累计未变化但单次计数冲突，未重复计入");
            }
            return;
        }
        let reset = total
            .zip(previous)
            .is_some_and(|(new, old)| new.decreases(old));
        if reset {
            self.warn("累计计数回退或重置，无法连续对账");
            self.state.epoch += 1;
        }
        let session = self.session.as_deref().unwrap_or_default();
        let anchored = total
            .and_then(|c| c.total)
            .map(|t| hash(&format!("{session}:cumulative:{}:{t}", self.state.epoch)));
        // After a rollback, an unkeyed record could be an old replay.
        // Keep the new baseline, never charge the disputed transition.
        let reliable = explicit.is_some() || (anchored.is_some() && !reset);
        let id = explicit
            .or(anchored)
            .unwrap_or_else(|| hash(&format!("{session}:line:{}", self.state.lines)));
        if seen.contains_key(&id) {
            self.warn("累计位置冲突，未重复计入");
            return;
        }
        let delta = match (total, previous) {
            (Some(new), Some(old)) if !reset => Some(new.combine(old, sub)),
            (Some(new), None) if self.rows.is_empty() => Some(new),
            _ => None,
        };
        let mut usage = last.or(delta).unwrap_or_default();
        if !reliable {
            self.warn("缺少响应标识及可靠累计位置，用量未知");
            usage = Count::default();
        } else if usage.invalid() || total.is_some_and(|c| c.invalid()) {
            self.warn("单次或累计总量与明细冲突，用量未知");
            usage = Count::default();
        } else if let (Some(one), Some(diff)) = (last, delta) {
            if one.conflicts(diff) {
                // A missing event may leave a gap. Do not assign the gap to a
                // single response or a question. Only keep its native count.
                self.warn("累计增量与单次计数不符，仅保留可核验的单次值");
                if one.total.zip(diff.total).is_some_and(|(a, b)| a > b) {
                    usage = Count::default();
                }
            } else {
                usage = one.combine(diff, Option::or);
            }
        }
        if !usage.complete() || total.is_some_and(|c| !c.complete()) {
            self.warn("计量字段缺失或不确定，未知项不按零处理");
        }
        let uncached = sub(usage.input, usage.cached);
        let at = event["timestamp"]
            .as_str()
            .filter(|v| v.len() <= 40 && OffsetDateTime::parse(v, &Rfc3339).is_ok())
            .unwrap_or_default();
        let s = &mut self.state;
        s.cumulative = total.or_else(|| match previous {
            Some(prev) => Some(prev.combine(usage, add)),
            None if self.rows.is_empty() => Some(usage),
            None => None,
        });
        let name = info["model"]
            .as_str()
            .or_else(|| p["model"].as_str())
            .unwrap_or(&s.model);
        let row = Row {
            id: id.clone(),
            turn: s.turn,
            at: at.into(),
            model: model(name),
            usage,
            uncached,
            net: add(uncached, usage.output),
            tools: std::mem::take(&mut s.tools),
            failures: std::mem::take(&mut s.failures),
        };
        s.last_row = Some(self.rows.len());
        seen.insert(id, self.rows.len());
        self.rows.push(row);
    }
}

// Verify all committed bytes, not just file length, mtime or the final line.
// A same-size rewrite and replacement at the same path both trigger a rebuild.
// Hashing is streamed. JSON decoding and counter reconciliation are append-only.
fn resume(file: &mut File, prior: Option<&Value>, len: u64) -> Option<(Snapshot, Sha256)> {
    let mut snap: Snapshot = serde_json::from_value(prior?.clone()).ok()?;
    let s = &snap.state;
    if s.version != VERSION || s.offset > len {
        return None;
    }
    let mut prefix = Sha256::new();
    if std::io::copy(&mut file.take(s.offset), &mut prefix).ok()? != s.offset
        || format!("{:x}", prefix.clone().finalize()) != snap.prefix
    {
        return None;
    }
    snap.warnings.truncate(s.warnings);
    Some((snap, prefix))
}

pub fn read(mut file: File, prior: Option<&Value>) -> Result<Value, String> {
    let len = file.metadata().map_err(|_| IO_ERROR)?.len();
    read_to(&mut file, prior, len, false)
}

pub(super) fn read_to(
    file: &mut File,
    prior: Option<&Value>,
    len: u64,
    tracking: bool,
) -> Result<Value, String> {
    file.seek(SeekFrom::Start(0)).map_err(|_| IO_ERROR)?;
    let (mut snap, mut prefix) = match resume(file, prior, len) {
        Some(pair) if !pair.0.state.unterminated => pair,
        // A live grant covers appends, not replacement of committed bytes.
        None if tracking && prior.is_some() => return Err(IO_ERROR.into()),
        _ => {
            file.seek(SeekFrom::Start(0)).map_err(|_| IO_ERROR)?;
            (Snapshot::default(), Sha256::new())
        }
    };
    snap.state.version = VERSION;
    let mut seen: HashMap<_, _> = snap
        .rows
        .iter()
        .enumerate()
        .map(|(i, r)| (r.id.clone(), i))
        .collect();
    let mut input = BufReader::new(file.take(len - snap.state.offset));
    let mut line = Vec::new();
    let mut partial = false;
    while snap.state.offset < len {
        line.clear();
        let n = (&mut input)
            .take(MAX_LINE + 1)
            .read_until(b'\n', &mut line)
            .map_err(|_| IO_ERROR)? as u64;
        if n == 0 {
            return Err(IO_ERROR.into());
        }
        let mut terminated = line.last() == Some(&b'\n');
        if n > MAX_LINE {
            prefix.update(&line);
            snap.state.offset += n;
            while !terminated && snap.state.offset < len {
                line.clear();
                let more = (&mut input)
                    .take(MAX_LINE)
                    .read_until(b'\n', &mut line)
                    .map_err(|_| IO_ERROR)? as u64;
                if more == 0 {
                    return Err(IO_ERROR.into());
                }
                prefix.update(&line);
                snap.state.offset += more;
                terminated = line.last() == Some(&b'\n');
            }
            snap.state.unterminated = !terminated;
            snap.state.lines += 1;
            snap.warn("单行过大，已跳过");
            continue;
        }
        let bytes = if snap.state.lines == 0 {
            line.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&line)
        } else {
            &line
        };
        if !bytes.iter().all(u8::is_ascii_whitespace) {
            let parsed = serde_json::from_slice::<Value>(bytes);
            if !terminated && parsed.is_err() {
                partial = true;
                break;
            }
            snap.state.lines += 1;
            match parsed {
                Ok(v) if v["type"].is_string() => snap.event(&v, &mut seen),
                _ => snap.warn("损坏或不支持的记录，已跳过"),
            }
        } else {
            snap.state.lines += 1;
        }
        prefix.update(&line);
        snap.state.offset += n;
        snap.state.unterminated = !terminated;
    }
    snap.prefix = format!("{:x}", prefix.finalize());
    snap.state.warnings = snap.warnings.len();
    if partial {
        snap.warnings.push("末行截断，等待写入完整后再计量".into())
    }
    if snap.session.is_none() {
        snap.warnings.push("无法核实会话标识".into())
    }
    if snap.rows.is_empty() {
        snap.warnings.push("暂无可核验的原生用量".into())
    }
    snap.complete = snap.warnings.is_empty();
    serde_json::to_value(snap).map_err(|_| "无法保存本地统计".into())
}
#[cfg(test)]
mod tests;
