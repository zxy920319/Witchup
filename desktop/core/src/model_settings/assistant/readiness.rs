//! Explicit, per-operation readiness. Never turn a local observation into a grant.
use super::*;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Check {
    pub operation: String,
    pub tool: String,
}

fn hook(
    rows: &Value,
    project: &str,
    tool: &str,
    now: u64,
) -> (&'static str, &'static str, &'static str, Vec<Value>) {
    let mut sessions = vec![];
    for item in rows["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| r["project"] == project && r["agent"] == tool)
    {
        let Some(reference) = item["session"].as_str() else {
            continue;
        };
        let stamp = item["activity"]["observed"].as_u64().unwrap_or(0);
        let state = if item["hooksDisabled"] == true {
            "not_applicable"
        } else if item["profileChanged"] == true || stamp == 0 || stamp > now {
            "unknown"
        } else if now - stamp > 300 {
            "attention"
        } else {
            "ready"
        };
        sessions.push(json!({"instance":reference,"observed_at":stamp,"state":state}));
    }
    let status = match sessions.as_slice() {
        [v] if v["state"] == "ready" => ("ready", "已收到当前实例的事件", "无需修复"),
        [v] if v["state"] == "attention" => ("attention", "事件证据已过期", "重新核对活动"),
        [v] if v["state"] == "not_applicable" => {
            ("not_applicable", "此委托已禁用 Hook", "可手动接入")
        }
        [] if tool != "codex" && tool != "cursor" => {
            ("not_applicable", "没有可用的事件来源", "可手动接入")
        }
        [] | [_] => ("unknown", "尚无有效事件", "打开新会话后复检，或手动接入"),
        _ => (
            "unknown",
            "多个实例分别显示，不推断当前实例",
            "在工具实例中核对具体委托",
        ),
    };
    (status.0, status.1, status.2, sessions)
}

pub(super) fn inspect(
    dir: &Path,
    link: &Link,
    project: &str,
    view: &Value,
    q: &Check,
) -> Result<Value> {
    let op = q.operation.as_str();
    let tool = q.tool.as_str();
    if !matches!(op, "manual" | "development" | "hook")
        || !matches!(
            tool,
            "codex" | "dsh" | "agy" | "grok" | "codebuddy" | "cursor" | "other"
        )
    {
        return Err("unsupported check".into());
    }
    let client = crate::tools::proposal::task_client_status();
    let repo = &view["summary"]["repository"];
    let location = view["directory"].as_str();
    let binding = link.development.as_ref().filter(|b| b.project == project);
    let same = binding.is_some_and(|b| {
        location.is_some_and(|path| {
            repo["id"]
                .as_u64()
                .is_some_and(|n| b.matches_repository(n, Path::new(path)))
        })
    });
    let approved = same && binding.is_some_and(|b| b.advertised() == Some(tool));
    let rows = if op == "hook" && tool == "codex" && client == "verified" && binding.is_some() {
        tool_instances(dir, true).unwrap_or_default()
    } else {
        Value::Null
    };
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    let scope = json!({"project":project,"repository":repo["id"],"device":link.device,"tool":tool});
    let revision = repo["binding_revision"].as_u64().unwrap_or_default();
    let mut checks = vec![];
    let mut add = |code: &str, source: &str, status: (&str, &str, &str)| {
        checks.push(json!({"code":code,"scope":scope,"source":source,"operation":op,
        "state":status.0,"reason":status.1,"next_action":status.2,"observed_at":now,"revision":revision}))
    };
    add(
        "PROJECT_MATCH",
        "github",
        if view["state"] == "unsupported" {
            ("unknown", "Hub 未提供仓库摘要", "使用看板地址")
        } else if repo.is_null() {
            ("not_applicable", "项目没有仓库", "可在 Hub 手动记录")
        } else if location.is_some() {
            ("ready", "本地目录和仓库编号相符", "无需重新选择")
        } else {
            (
                "attention",
                "本机目录尚未核实",
                "选择仓库或从已授权目录匹配",
            )
        },
    );
    add(
        "CLIENT_COMPATIBLE",
        "signed_client",
        if client == "verified" {
            ("ready", "任务组件已核验", "无需更新")
        } else {
            ("blocked", client, "安装或更新任务组件，仅受管开发依赖它")
        },
    );
    add(
        "TOOL_APPROVED",
        "local_grant",
        if approved {
            ("ready", "当前工具与本机项目授权一致", "派发前仍需 Hub 复核")
        } else if !same {
            (
                "blocked",
                "没有匹配该目录的开发授权",
                "核对开发仓库和派发范围",
            )
        } else {
            (
                "blocked",
                "工具未获准或授权版本已变化",
                "核对所选工具，不会自动切换",
            )
        },
    );
    let (state, reason, next, instances) = hook(&rows, project, tool, now);
    let mut plan = None;
    let mut source = "dispatch_event";
    let mut hook_state = (state, reason, next);
    if op == "hook" && tool == "cursor" && client == "verified" {
        source = "cursor_plan";
        if let Some((digest, changed)) = crate::tools::mobile::cursor_preview() {
            if changed {
                plan = Some(digest);
                hook_state = (
                    "attention",
                    "检测到依赖旧脚本的 Cursor 启动配置",
                    "核对迁移预览，更新后复检",
                )
            } else {
                hook_state = ("unknown", "配置存在，尚未验证事件", "新开会话后复检")
            }
        }
    }
    add("HOOK_WORKING", source, hook_state);
    let (status, action) = next_action(op, &checks);
    Ok(
        json!({"state":status,"next":action,"checks":checks,"instances":instances,"cursorPlan":plan,
        "expires":now+60,"handoff":handoff(&checks,now)}),
    )
}

fn next_action(op: &str, checks: &[Value]) -> (String, String) {
    let relevant: &[&str] = match op {
        "development" => &["PROJECT_MATCH", "CLIENT_COMPATIBLE", "TOOL_APPROVED"],
        "hook" => &["HOOK_WORKING"],
        _ => &[],
    };
    for k in relevant {
        if let Some(c) = checks
            .iter()
            .find(|c| c["code"] == *k && c["state"] != "ready")
        {
            return (
                c["state"].as_str().unwrap_or("unknown").to_string(),
                c["next_action"].as_str().unwrap_or("重新检查").to_string(),
            );
        }
    }
    (
        "ready".into(),
        match op {
            "development" => "打开 Hub 核对工单并选择获准工具",
            "hook" => "已收到事件",
            _ => "复制看板地址，手动接入",
        }
        .into(),
    )
}
/// Allowlisted handoff for a compatible, authorized Hub. Never extend the legacy lease.
fn handoff(checks: &[Value], now: u64) -> Vec<Value> {
    checks.iter().map(|c|json!({"code":c["code"],"operation":c["operation"],
        "state":if c["observed_at"].as_u64().is_some_and(|at|at<=now && now-at<60){c["state"].clone()}else{json!("unknown")},
        "observed_at":c["observed_at"],"revision":c["revision"]})).collect()
}

#[test]
fn scoped_operations_and_redaction() {
    let v = json!([{"code":"CLIENT_COMPATIBLE","state":"blocked","reason":"private","scope":{"id":"secret"},"next_action":"update","observed_at":20},
        {"code":"HOOK_WORKING","state":"attention","next_action":"repair","observed_at":30}]);
    let checks = v.as_array().unwrap();
    assert_eq!(next_action("manual", checks).0, "ready");
    assert_eq!(next_action("development", checks).1, "update");
    assert_eq!(next_action("hook", checks).1, "repair");
    let clean = handoff(checks, 80);
    assert_eq!(clean[0]["state"], "unknown");
    assert_eq!(clean[1]["state"], "attention");
    assert!(!json!(clean).to_string().contains("secret"));
    let rows = json!({"items":[{"agent":"codex","project":"p","session":"a","activity":{"observed":100}},
        {"agent":"codex","project":"p","session":"b","activity":{"observed":1}},
        {"agent":"codex","project":"q","session":"c","activity":{"observed":390}}]});
    let (status, _, _, instances) = hook(&rows, "p", "codex", 400);
    assert_eq!(status, "unknown");
    assert_eq!(instances.len(), 2);
    assert_eq!(instances[0]["state"], "ready");
    assert_eq!(instances[1]["state"], "attention");
    assert_eq!(hook(&rows, "none", "codex", 400).0, "unknown");
}
