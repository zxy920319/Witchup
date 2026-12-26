use crate::model_settings::assistant;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

pub fn query(dir: &Path, hub: bool) -> Result<Value, String> {
    let source = assistant::session_sources(dir, hub).map_err(|_| {
        if hub {
            "无法核对 Hub 授权或会话，请检查连接，或只读本机。"
        } else {
            "无法核对本机开发授权，请检查设备连接。"
        }
        .to_owned()
    })?;
    if source.is_null() {
        return Err("没有有效的开发授权，请在设备连接中核对项目绑定。".into());
    }
    Ok(project(&source, hub))
}

fn text<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or_default()
}
fn timestamp(v: &Value, k: &str) -> i64 {
    OffsetDateTime::parse(text(v, k), &Rfc3339).map_or(0, |t| t.unix_timestamp().max(0))
}
fn uuid(s: &str) -> bool {
    s.len() == 36
        && s.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
        && s.bytes().any(|b| b != b'0' && b != b'-')
}
fn list<'a>(v: &'a Value, k: &str) -> &'a [Value] {
    v[k].as_array().map_or(&[], Vec::as_slice)
}
// A renderer supplies a selection, never an origin. Resolve it again against
// the current sealed pairing and the project's current authorized ticket keys.
pub fn board(dir: &Path, scope: &str, project: &str, ticket: &str) -> Option<String> {
    if !uuid(project) || (!ticket.is_empty() && !uuid(ticket)) {
        return None;
    }
    let data = assistant::session_sources(dir, true).ok()?;
    board_link(&data, scope, project, ticket)
}

fn board_link(input: &Value, scope: &str, project: &str, ticket: &str) -> Option<String> {
    if scope.is_empty() || input["scope"] != scope || !uuid(project) {
        return None;
    }
    let origin = text(input, "boardOrigin");
    let parsed = url::Url::parse(origin).ok()?;
    if parsed.scheme() != "https" || parsed.origin().ascii_serialization() != origin {
        return None;
    }
    let src = list(input, "sources")
        .iter()
        .find(|s| s["project"] == project && s["keys"].is_object())?;
    let mut link = format!("{origin}/app/#board?project={project}");
    if !ticket.is_empty() {
        if !uuid(ticket) || !src["keys"][ticket].is_string() {
            return None;
        }
        link.push_str(&format!("&ticket={ticket}"));
    }
    Some(link)
}
fn name(v: &Value) -> &str {
    text(v, "repo")
        .strip_prefix("https://github.com/")
        .and_then(|r| r.strip_suffix(".git"))
        .filter(|s| {
            s.split('/').count() == 2
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"/.-_".contains(&b))
        })
        .unwrap_or_else(|| text(v, "project"))
}

// The activity API is not a meter. Only accept an authorized, execution-bound
// local projection with non-overlapping request coverage. Never consume a
// provider's transcript, an event count or fields in remote observations.
fn usage(row: &Value) -> Option<Value> {
    let u = &row["localUsage"];
    if u["execution"] != row["execution"]
        || u["request"] != row["request"]
        || u["source"] != "WI-068"
        || u["authorized"] != true
        || u["exclusive"] != true
        || !uuid(text(row, "execution"))
        || !uuid(text(row, "request"))
    {
        return None;
    }
    let input = u["input"].as_u64()?;
    let output = u["output"].as_u64()?;
    let total = input
        .checked_add(output)
        .filter(|n| *n <= 9_007_199_254_740_991)?;
    let cached = u["cached"].as_u64().filter(|n| *n <= input);
    let reasoning = u["reasoning"].as_u64().filter(|n| *n <= output);
    let mut groups = vec![];
    let mut remaining = total;
    for group in list(u, "groups").iter().take(10) {
        let n = group["tokens"].as_u64()?;
        remaining = remaining.checked_sub(n)?;
        let category = match text(group, "category") {
            s @ ("开发" | "分析" | "调试" | "测试" | "环境" | "协作" | "重试") => s,
            _ => "未归类",
        };
        groups.push(json!({"category":category,"tokens":n}));
    }
    if remaining > 0 {
        groups.push(json!({"category":"未归类","tokens":remaining}));
    }
    let model = u["model"].as_str().filter(|s| {
        s.len() <= 80
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-:/".contains(&b))
    });
    Some(
        json!({"input":input,"output":output,"total":total,"cached":cached,"reasoning":reasoning,
        "groups":groups,"model":model,"partial":u["complete"]!=true,"source":"WI-068"}),
    )
}

fn hub_state(item: &Value) -> (&'static str, &'static str) {
    if item["activity"] == "ended" {
        return ("ended", "会话已结束");
    }
    if item["expired"] == true {
        return ("expired", "状态过期");
    }
    if item["connection"] == "disconnected" {
        return ("offline", "已断开");
    }
    match text(item, "activity") {
        "running" => ("running", "工作中"),
        "waiting" => (
            "waiting",
            match text(item, "waiting_for") {
                "approval" => "等待审批",
                "user" => "等待答复",
                _ => "等待中",
            },
        ),
        "idle" => ("idle", "本轮停止"),
        "error" => ("error", "发生错误"),
        _ => ("unknown", "状态未知"),
    }
}
fn local_state(item: &Value) -> (&'static str, &'static str) {
    match text(item, "phase") {
        "running" => ("running", "本机执行中"),
        "paused" => ("idle", "委托已暂停"),
        "stopped" => ("idle", "委托已停止"),
        "failed" => ("error", "委托失败"),
        "retryable" => ("idle", "委托可重试"),
        "needs_input" => ("waiting", "等待答复"),
        "waiting" => ("waiting", "等待外部条件"),
        "merge" => ("waiting", "等待合并"),
        "review" => ("waiting", "待核对成果"),
        "done" => ("ended", "委托已完成"),
        _ => ("unknown", "委托状态待核对"),
    }
}
fn action(row: &Value) -> &'static str {
    match text(&row["last_event"], "kind") {
        "session_start" => "建立会话",
        "turn_start" => "开始新一轮",
        "tool_start" => "开始使用工具",
        "tool_end" => "结束工具调用",
        "resumed" => "恢复工作",
        "child_start" => "启动子会话",
        "child_end" => "子会话结束",
        "heartbeat" => "最近联系",
        "disconnect" => "断开连接",
        "session_end" => "会话结束",
        "wait_user" => "等待用户答复",
        "wait_approval" => "等待审批",
        "stop" => "本轮停止",
        "interrupt" => "本轮中断",
        "failure" => "报告失败",
        _ => "活动未知",
    }
}

fn project(input: &Value, hub: bool) -> Value {
    let mut rows = BTreeMap::<String, Value>::new();
    let mut joins = BTreeMap::<String, BTreeSet<String>>::new();
    let mut partial = input["partial"] == true;
    let sources = list(input, "sources");
    for source in sources {
        let project = text(source, "project");
        for item in list(source, "items") {
            let device = text(item, "device_id");
            let agent = text(item, "agent");
            let child = text(item, "child_id");
            if !uuid(device)
                || (!child.is_empty() && !uuid(child))
                || agent.is_empty()
                || agent.len() > 63
                || !agent
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
            {
                partial = true;
                continue;
            }
            // Never join on tool, folder or display label alone. Only consume
            // bindings from the exact project which authorized this response.
            let mut bindings = list(item, "bindings")
                .iter()
                .filter(|b| b["project_id"] == project && uuid(text(b, "session_id")))
                .collect::<Vec<_>>();
            bindings.sort_by_key(|b| text(b, "session_id"));
            let Some(first) = bindings.first() else {
                partial = true;
                continue;
            };
            let session = text(first, "session_id");
            let key = format!("hub/{project}/{device}/{agent}/{session}/{child}");
            let mut tickets = BTreeSet::new();
            if child.is_empty() {
                for b in bindings {
                    for ticket in list(b, "tickets") {
                        let id = text(ticket, "ticket_id");
                        if !uuid(id) {
                            continue;
                        }
                        tickets.insert(id);
                        let execution = text(ticket, "execution_id");
                        if project == input["project"]
                            && device == input["device"]
                            && uuid(execution)
                        {
                            let binding = text(b, "session_id");
                            joins
                                .entry(format!("{agent}/{binding}/{id}/{execution}"))
                                .or_default()
                                .insert(key.clone());
                        }
                    }
                }
            }
            let contact = timestamp(item, "last_contact");
            let (state, title) = hub_state(item);
            let activity = timestamp(item, "last_activity");
            let labels: Vec<_> = tickets
                .iter()
                .map(|id| {
                    source["keys"][*id]
                        .as_str()
                        .filter(|s| {
                            !s.is_empty()
                                && s.len() <= 64
                                && s.bytes()
                                    .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
                        })
                        .unwrap_or(id)
                })
                .collect();
            let row = json!({"ref":key,"agent":agent,"device":device,"project":name(source),"ticketLabels":labels,
                "waitingFor":match text(item,"waiting_for") {"approval"=>"approval","user"=>"user",_=>""},
                "board":source["keys"].is_object(),
                "projectId":project,"session":session,"child":child,"tickets":tickets,
                "time":activity,"contact":contact,"lastTool":timestamp(item,"last_tool"),"action":action(item),
                "expiry":timestamp(item,"expires_at"),"state":state,"title":title,"source":"Hub"});
            // Offset pagination can overlap if a session moves during refresh.
            // Publish the newest observation once and flag a possible gap.
            if rows.contains_key(&key) {
                partial = true;
            }
            if rows
                .get(&key)
                .is_none_or(|old| old["contact"].as_i64().unwrap_or(0) < contact)
            {
                rows.insert(key, row);
            }
        }
    }
    for local in list(input, "items") {
        if local["project"] != input["project"] || !uuid(text(local, "request")) {
            continue;
        }
        let agent = text(local, "agent");
        let request = text(local, "request");
        let session = text(local, "hubSession");
        let ticket = text(local, "ticket");
        let execution = text(local, "execution");
        let join = format!("{agent}/{session}/{ticket}/{execution}");
        let (state, title) = local_state(local);
        let at = local["lastAnswer"]
            .as_i64()
            .or_else(|| local["started"].as_i64())
            .unwrap_or_default();
        let key = joins
            .get(&join)
            .filter(|set| set.len() == 1)
            .and_then(|set| set.first())
            .filter(|k| rows[*k]["request"].is_null())
            .cloned()
            .unwrap_or_else(|| format!("local/{request}"));
        let row=rows.entry(key.clone()).or_insert_with(||json!({"ref":key,"project":name(input),"projectId":input["project"],
            "agent":agent,"device":input["device"],"tickets":uuid(ticket).then_some(ticket).into_iter().collect::<Vec<_>>(),
            "time":at,"contact":at,"state":state,"title":title,"source":"本机","action":title}));
        if row["source"] == "Hub" {
            row["source"] = json!("Hub · 本机");
        }
        for field in [
            "request",
            "key",
            "execution",
            "turn",
            "pendingReceipt",
            "worktree",
            "branch",
        ] {
            row[field] = local[field].clone();
        }
        if let Some(head) = local["head"]
            .as_str()
            .filter(|s| s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            let prefix = format!("https://github.com/{}/pull/", name(input));
            let url = text(local, "prUrl");
            if url
                .strip_prefix(&prefix)
                .and_then(|s| s.parse::<u64>().ok())
                .is_some_and(|x| x > 0)
            {
                row["prUrl"] = json!(url);
                row["head"] = json!(head);
            }
        }
        row["usage"] = json!(usage(local));
        row["localState"] = json!(title);
        row["localPhase"] = local["phase"].clone();
        row["blocked"] = local["blocked"].clone();
        row["quota"] = local["quota"].clone();
    }
    let mut items = rows.into_values().collect::<Vec<_>>();
    items.sort_by_key(|row| std::cmp::Reverse(row["contact"].as_i64().unwrap_or(0)));
    let mut events = items
        .iter()
        .filter(|row| row["time"].as_i64().is_some_and(|t| t > 0))
        .map(|r| {
            let action = if r["action"] == "最近联系" {
                "最近活动"
            } else {
                text(r, "action")
            };
            json!({"ref":r["ref"],"time":r["time"],"device":r["device"],"actor":"Agent",
            "id":format!("{}:{}",text(r,"ref"),r["time"]),"project":r["project"],
            "title":format!("{} · {}",text(r,"agent"),action),"detail":r["key"].as_str().or_else(||r["ticketLabels"][0].as_str())})
        })
        .collect::<Vec<_>>();
    for source in sources {
        let project = name(source);
        for change in list(source, "changes").iter().take(5) {
            let Some(number) = change["Number"].as_u64() else {
                continue;
            };
            let url = format!("https://github.com/{project}/pull/{number}");
            let sha = text(change, "SHA");
            let merged = timestamp(change, "Merged");
            if merged == 0
                || !source["github"].is_u64()
                || change["Repo"] != source["github"]
                || change["URL"] != url
                || !super::github_pr(&url)
                || sha.len() != 40
                || !sha.bytes().all(|c| c.is_ascii_hexdigit())
            {
                continue;
            }
            events.push(
                json!({"project":project,"id":format!("merged/{project}/{number}"),"ref":url,
                "title":format!("PR #{number} 已合并"),"detail":"Hub 合并记录","time":merged,
                "actor":"未知","device":"Hub","commit":sha,"prUrl":url}),
            );
        }
    }
    let notice = if !hub {
        "仅本机受托记录，尚未核对 Hub"
    } else if sources.is_empty() && partial {
        "暂无可核验的 Hub 读取连接，仅显示本机记录"
    } else if partial {
        "只显示已核对的项目，部分 Hub 活动不可用"
    } else {
        "已核对 Hub 活动及本机委托"
    };
    json!({"scope":input["scope"],"items":items,"sources":sources.len(),"partial":partial,"hub":hub,"events":events,"notice":notice})
}
#[cfg(test)]
mod tests {
    use super::*;
    const DEVICE: &str = "12345678-1000-4000-8000-000000000001";
    const PROJECT: &str = "12345678-1000-4000-8000-000000000002";
    const SESSION: &str = "12345678-1000-4000-8000-000000000003";
    const EXEC: &str = "12345678-1000-4000-8000-000000000004";
    const REQUEST: &str = "12345678-1000-4000-8000-000000000005";
    const TICKET: &str = "12345678-1000-4000-8000-000000000006";
    const CHILD: &str = "12345678-1000-4000-8000-000000000007";
    fn source() -> Value {
        let repo = "https://github.com/example/demo.git";
        let stream = json!({"agent":"codex","device_id":DEVICE,"activity":"waiting","waiting_for":"approval","expired":false,
        "last_contact":"2026-01-02T00:00:00Z","last_activity":"2026-01-01T00:00:00Z",
        "last_event":{"kind":"heartbeat","raw":"PRIVATE"},"usage":{"input":999999},
        "bindings":[{"project_id":PROJECT,"session_id":SESSION,"tickets":[
           {"ticket_id":TICKET,"execution_id":EXEC},{"ticket_id":REQUEST},
        ]}]});
        let local = json!({"request":REQUEST,"project":PROJECT,"ticket":TICKET,"execution":EXEC,
          "agent":"codex","hubSession":SESSION,"key":"DEMO-1","phase":"done","session":"PRIVATE"});
        json!({"device":DEVICE,"project":PROJECT,"repo":repo,"items":[local],"sources":[
            {"project":PROJECT,"repo":repo,"items":[stream.clone(),stream]}]})
    }
    #[test]
    fn board_targets_require_the_current_scope_project_and_ticket() {
        let mut sample = source();
        sample["boardOrigin"] = json!("https://example.invalid");
        sample["scope"] = json!("a");
        sample["sources"][0]["keys"] = json!({(TICKET):"DEMO-1"});
        assert_eq!(
            board_link(&sample, "a", PROJECT, TICKET),
            Some(format!(
                "https://example.invalid/app/#board?project={PROJECT}&ticket={TICKET}"
            ))
        );
        assert!(board_link(&sample, "a", PROJECT, "").is_some());
        assert!(board_link(&sample, "b", PROJECT, TICKET).is_none());
        assert!(board_link(&sample, "a", DEVICE, TICKET).is_none());
        assert!(board_link(&sample, "a", PROJECT, REQUEST).is_none());
        sample["boardOrigin"] = json!("https://example.invalid/another");
        assert!(board_link(&sample, "a", PROJECT, TICKET).is_none());
    }
    #[test]
    fn project_metadata_never_leaks_bodies_or_other_repositories() {
        let mut sample = source();
        let src = &mut sample["sources"][0];
        src["keys"] = json!({(TICKET):"DEMO-1"});
        src["github"] = json!(87);
        let mut row = json!({"Number":19,"Repo":87,"SHA":"b".repeat(40),
            "URL":"https://github.com/example/demo/pull/19","Merged":"2026-01-02T00:00:00Z",
            "Data":{"Body":"PRIVATE"}});
        src["changes"] = json!([row]);
        row["Repo"] = json!(54);
        src["changes"].as_array_mut().unwrap().push(row);
        let result = project(&sample, true);
        assert_eq!(list(&result, "events").len(), 2);
        assert_eq!(
            result["events"][1]["prUrl"],
            "https://github.com/example/demo/pull/19"
        );
        assert!(!result.to_string().contains("PRIVATE"));
        assert!(
            result["items"][0]["ticketLabels"]
                .as_array()
                .unwrap()
                .contains(&json!("DEMO-1"))
        );
    }
    #[test]
    fn exact_binding_joins_while_children_no_ticket_and_weak_links_remain_separate() {
        let mut s = source();
        let mut child = s["sources"][0]["items"][0].clone();
        child["child_id"] = json!(CHILD);
        let mut unbound = child.clone();
        unbound["child_id"] = Value::Null;
        unbound["bindings"][0]["session_id"] = json!(DEVICE);
        unbound["bindings"][0]["tickets"] = json!([]);
        let mut denied = unbound.clone();
        denied["bindings"][0]["project_id"] = json!(EXEC);
        s["sources"][0]["items"]
            .as_array_mut()
            .unwrap()
            .extend([child, unbound, denied]);
        let result = project(&s, true);
        assert!(result["partial"] == true);
        assert_eq!(list(&result, "items").len(), 3);
        assert_eq!(list(&result, "events").len(), 3);
        assert!(!result.to_string().contains("PRIVATE"));
        assert!(!result.to_string().contains("999999"));
        let row = list(&result, "items")
            .iter()
            .find(|r| r["request"] == REQUEST)
            .unwrap();
        assert_eq!(row["title"], "等待审批");
        assert_eq!(row["source"], "Hub · 本机");
        assert!(row["usage"].is_null());
        assert_eq!(list(row, "tickets").len(), 2);
        assert!(row["time"].as_i64() < row["contact"].as_i64());
        assert!(
            list(&result, "items")
                .iter()
                .filter(|r| r["request"].is_null())
                .all(|r| list(r, "tickets").is_empty())
        );
        s["items"][0]["execution"] = json!(REQUEST);
        assert_eq!(list(&project(&s, true), "items").len(), 4);
    }
    #[test]
    fn local_counts_are_never_inferred_from_activity_or_cached_subsets() {
        let mut s = source();
        let r = &mut s["items"][0];
        r["localUsage"] = json!({"source":"WI-068","execution":EXEC,"request":REQUEST,"authorized":true,
            "exclusive":true,"input":100,"cached":80,"output":20,"reasoning":5,"groups":[{"tokens":87,"category":"开发"}]});
        let u = usage(r).unwrap();
        assert_eq!(u["total"], 120);
        assert_eq!(u["groups"][1]["tokens"], 33);
        r["localUsage"]["exclusive"] = json!(false);
        assert!(usage(r).is_none());
        r["localUsage"]["exclusive"] = json!(true);
        r["localUsage"]["request"] = json!(EXEC);
        assert!(usage(r).is_none());
        r["localUsage"]["request"] = json!(REQUEST);
        r["localUsage"]["groups"][0]["tokens"] = json!(121);
        assert!(usage(r).is_none());
        r["localUsage"]["groups"] = json!([]);
        r["localUsage"]["input"] = json!(0);
        r["localUsage"]["output"] = json!(0);
        assert_eq!(usage(r).unwrap()["total"], 0);
    }
    #[test]
    fn missing_grant_is_not_a_valid_empty_snapshot() {
        let d = tempfile::tempdir().unwrap();
        assert!(query(d.path(), false).is_err());
        assert!(query(d.path(), true).is_err());
        assert!(!crate::names::db_path(d.path()).exists());
        assert_eq!(
            hub_state(&json!({"activity":"waiting","expired":true})).0,
            "expired"
        );
        assert_eq!(hub_state(&json!({"activity":"idle"})).0, "idle");
        assert_eq!(
            hub_state(&json!({"connection":"disconnected"})).0,
            "offline"
        );
    }
}
