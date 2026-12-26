//! Project actionable facts from already authorized Workspace sources. Nothing
//! in this module reviews a PR, acknowledges a ticket, retries a job or sends
//! notifications. Seen and deferred are private local display preferences.
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, path::Path};

fn text<'a>(row: &'a Value, k: &str) -> &'a str {
    row[k].as_str().unwrap_or("")
}
fn hash(data: Value) -> String {
    format!("{:x}", Sha256::digest(data.to_string().as_bytes()))
}
fn db(dir: &Path) -> crate::Result<rusqlite::Connection> {
    let c = crate::store::control(dir)?;
    c.execute_batch("CREATE TABLE IF NOT EXISTS workspace_decision_flags(
        token TEXT PRIMARY KEY, seen INTEGER NOT NULL, later INTEGER NOT NULL, updated INTEGER NOT NULL)")?;
    Ok(c)
}
pub fn update(dir: &Path, token: &str, action: &str, now: u64) -> crate::Result<Value> {
    if token.len() != 64 || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("invalid marker".into());
    }
    let (seen, later) = match action {
        "decision_seen" => (1, 0),
        "decision_later" => (0, now + 3600),
        "decision_restore" => (0, 0),
        _ => return Err("invalid preference".into()),
    };
    let mut c = db(dir)?;
    let tx = c.transaction()?;
    let status=tx.query_row("INSERT INTO workspace_decision_flags VALUES(?1,?2,?3,?4)
        ON CONFLICT(token) DO UPDATE SET seen=max(seen,?2),later=CASE WHEN ?2=1 THEN later ELSE ?3 END,updated=?4
        RETURNING seen,later",rusqlite::params![token,seen,later,now],|r|Ok(json!({"seen":r.get::<_,bool>(0)?,"later":r.get::<_,u64>(1)?})))?;
    tx.execute(
        "DELETE FROM workspace_decision_flags WHERE updated + 5356800 < ?1",
        [now],
    )?;
    tx.commit()?;
    Ok(status)
}

struct Decision {
    rank: u8,
    reason: &'static str,
    route: &'static str,
    revision: Value,
    group: Option<Value>,
    expiry: u64,
}

fn consider(source: &str, r: &Value, now: u64) -> Option<Decision> {
    let simple = |rank, reason, route, revision| Decision {
        rank,
        reason,
        route,
        revision,
        group: None,
        expiry: now + 300,
    };
    if text(r, "ref").is_empty() || text(r, "project").is_empty() {
        return None;
    }
    if source == "trees" {
        let expiry = r["expiry"].as_u64().filter(|&t| t > now)?;
        return Some(Decision {
            expiry,
            ..simple(4, "核对缓存预算", "budget", r["time"].clone())
        });
    }
    if matches!(source, "pulls" | "pulls_shared") {
        if !super::github_pr(text(r, "url")) || r["draft"] != false {
            return None;
        }
        let revision = json!([
            r["head"],
            r["time"],
            r["checks"],
            r["review"],
            r["mergeable"]
        ]);
        let (rank, action) = if r["requested"] == true {
            (2, "请你评审")
        } else if r["mine"] == true {
            match () {
                _ if r["review"] == "CHANGES_REQUESTED" => (1, "按评审意见修改"),
                _ if r["mergeable"] == "CONFLICTING" => (1, "解决合并冲突"),
                _ if matches!(text(r, "checks"), "FAILURE" | "ERROR") => (1, "检查失败，请核对"),
                _ => return None,
            }
        } else {
            return None;
        };
        return Some(simple(rank, action, "pr", revision));
    }
    if !matches!(source, "sessions" | "hub") {
        return None;
    }
    if source == "hub"
        && r["state"] == "waiting"
        && r["board"] == true
        && let Some(expiry) = r["expiry"].as_u64().filter(|&t| t > now)
        && let Some(reason) = match text(r, "waitingFor") {
            "approval" => Some("等待你审批"),
            "user" => Some("等待你答复"),
            _ => None,
        }
    {
        return Some(Decision {
            expiry: expiry.min(now + 300),
            ..simple(0, reason, "board", json!([r["time"], r["waitingFor"]]))
        });
    }
    if text(r, "request").is_empty()
        || r["pendingReceipt"] == true
        || matches!(
            text(r, "state"),
            "expired" | "offline" | "unknown" | "ended" | "running"
        )
    {
        return None;
    }
    let revision = json!([
        r["request"],
        r["execution"],
        r["turn"],
        r["localPhase"],
        r["time"]
    ]);
    let (rank, reason) = match text(r, "localPhase") {
        "needs_input" => (0, "委托等待答复"),
        "review" if r["blocked"] == true => (0, "核对受阻的交付"),
        "retryable" | "failed" => {
            let q = &r["quota"];
            if q["status"] == "limited"
                && q["limitedAt"]
                    .as_u64()
                    .is_some_and(|t| t <= now && now - t < 3600)
            {
                // WI-095 currently only attests a single dispatch. Never
                // collapse independent incidents based on a model or clock.
                let group = ["accountRef", "windowRef", "incidentRef"]
                    .iter()
                    .all(|k| !text(q, k).is_empty())
                    .then(|| json!([q["accountRef"], q["windowRef"], q["incidentRef"]]));
                return Some(Decision {
                    group,
                    ..simple(
                        1,
                        "委托遇到限流，请核对额度",
                        "task",
                        json!([revision, q["limitedAt"]]),
                    )
                });
            }
            (3, "核对中断的委托")
        }
        _ => return None,
    };
    Some(simple(rank, reason, "task", revision))
}

fn project(source: &str, data: &Value, now: u64) -> Vec<Value> {
    let scope = text(data, "scope");
    if scope.is_empty() {
        return vec![];
    }
    let mut groups = BTreeMap::<String, Value>::new();
    for row in data["items"].as_array().into_iter().flatten() {
        let Some(d) = consider(source, row, now) else {
            continue;
        };
        let locator = match d.route {
            "task" => &row["request"],
            _ => &row["ref"],
        };
        let key = hash(json!([
            scope,
            d.route,
            d.reason,
            d.group.unwrap_or_else(|| locator.clone())
        ]));
        let group = groups.entry(key).or_insert_with(|| {
            json!({
                "rank":d.rank,"reason":d.reason,"route":d.route,"source":source,
                "expiry":d.expiry,"targets":{}
            })
        });
        let label = match d.route {
            "pr" => format!("#{} · {}", row["number"], text(row, "title")),
            "budget" => "查看空间管理".into(),
            _ => [
                text(row, "agent"),
                row["key"]
                    .as_str()
                    .or_else(|| row["ticketLabels"][0].as_str())
                    .unwrap_or_default(),
            ]
            .join(" "),
        };
        let target = hash(json!([locator, d.revision]));
        group["targets"][target.as_str()] = json!({"project":row["project"],"label":label.trim(),"id":target,
            "ref":row["ref"],"request":row["request"],"url":row["url"],
            "projectId":row["projectId"],"ticket":if row["tickets"].as_array().is_some_and(|v|v.len()==1){row["tickets"][0].clone()}else{Value::Null}});
    }
    let mut result = groups
        .into_iter()
        .map(|(key, mut group)| {
            let targets = group["targets"].take();
            let map = targets.as_object().unwrap();
            group["token"] = json!(hash(json!([key, map.keys().collect::<Vec<_>>()])));
            group["targets"] = json!(map.values().collect::<Vec<_>>());
            group["seen"] = json!(false);
            group["later"] = json!(0);
            group
        })
        .collect::<Vec<_>>();
    result.sort_by_key(|r| r["rank"].as_u64());
    result
}

pub fn attach(dir: &Path, source: &str, data: &mut Value, now: u64) -> crate::Result<()> {
    let mut rows = if source == "trees" {
        let items = super::trees::budget_alerts(dir, now)?;
        project(source, &json!({"items":items,"scope":"local-budget"}), now)
    } else {
        project(source, data, now)
    };
    if !rows.is_empty() {
        use rusqlite::OptionalExtension;
        let c = db(dir)?;
        let mut stmt =
            c.prepare("SELECT seen,later FROM workspace_decision_flags WHERE token=?1")?;
        for row in &mut rows {
            if let Some((seen, later)) = stmt
                .query_row([text(row, "token")], |r| {
                    Ok((r.get::<_, bool>(0)?, r.get::<_, u64>(1)?))
                })
                .optional()?
            {
                row["seen"] = json!(seen);
                row["later"] = json!(later);
            }
        }
    }
    data["decisions"] = json!(rows);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn blocked(name: &str) -> Value {
        json!({"project":name,"agent":"codex","request":name,"ref":name,"localPhase":"retryable","state":"idle","time":100,"turn":1,"execution":"turn",
             "quota":{"accountRef":"a","windowRef":"5h","incidentRef":"incident-1","limitedAt":100,"status":"limited"}})
    }
    #[test]
    fn exact_cause_across_three_projects_is_one_action() {
        let mut rows = vec![
            blocked("one"),
            blocked("two"),
            blocked("three"),
            blocked("two"),
        ];
        let result = |rows: &[Value], scope: &str| {
            project("sessions", &json!({"scope":scope,"items":rows}), 130)
        };
        let sample = result(&rows, "alice");
        assert_eq!(sample.len(), 1);
        assert_eq!(sample[0]["targets"].as_array().unwrap().len(), 3);
        assert_ne!(sample[0]["token"], result(&rows, "bob")[0]["token"]);
        rows.reverse();
        assert_eq!(sample, result(&rows, "alice"));
        for field in ["accountRef", "windowRef", "incidentRef"] {
            let mut other = rows.clone();
            other[2]["quota"][field] = json!("other");
            assert_eq!(result(&other, "alice").len(), 2);
        }
        for r in &mut rows {
            r["quota"]["accountRef"] = Value::Null;
        }
        assert_eq!(result(&rows, "alice").len(), 3);
    }
    #[test]
    fn only_explicit_user_actions_and_live_targets() {
        let mut entries = vec![];
        for (i, (wait, expiry)) in [
            ("approval", 161),
            ("user", 159),
            ("approval", 100),
            ("tool", 160),
            ("", 160),
        ]
        .iter()
        .enumerate()
        {
            entries.push(json!({"project":"project","ref":format!("s-{i}"),"waitingFor":wait,"board":true,"expiry":expiry,"state":"waiting"}));
        }
        for (n, state) in ["unknown", "expired", "offline", "ended", "running"]
            .iter()
            .enumerate()
        {
            let mut row = blocked(&format!("row-{n}"));
            row["state"] = json!(state);
            entries.push(row);
        }
        let mut pending = blocked("pending");
        pending["pendingReceipt"] = json!(true);
        entries.push(pending);
        let mut input = json!({"scope":"valid","items":entries});
        assert_eq!(project("hub", &input, 150).len(), 2);
        assert_eq!(project("hub", &input, 161).len(), 0);
        input["scope"] = Value::Null;
        assert!(project("hub", &input, 125).is_empty());
    }
    fn pr() -> Value {
        json!({"project":"example/app","ref":"repo#1","time":100,"draft":false,"requested":true,
        "number":1,"title":"Review","url":"https://github.com/example/app/pull/1"})
    }
    #[test]
    fn read_defer_acknowledge_and_new_failure_are_distinct() -> crate::Result<()> {
        let d = tempfile::tempdir()?;
        let read = |rows: Vec<Value>| -> crate::Result<Value> {
            let mut input = json!({"scope":"account-1","items":rows});
            attach(d.path(), "pulls", &mut input, 200)?;
            Ok(input["decisions"].clone())
        };
        let row = pr();
        let data = read(vec![row.clone()])?;
        let token = text(&data[0], "token");
        assert!(update(d.path(), token, "complete", 200).is_err());
        assert!(update(d.path(), "bad", "decision_seen", 200).is_err());
        update(d.path(), token, "decision_later", 200)?;
        update(d.path(), token, "decision_seen", 201)?;
        assert_eq!(read(vec![row.clone()])?[0]["seen"], true);
        assert_eq!(read(vec![row.clone()])?[0]["later"], 3800);
        update(d.path(), token, "decision_restore", 201)?;
        assert_eq!(read(vec![row.clone()])?[0]["later"], 0);
        let mut resolved = row.clone();
        resolved["requested"] = json!(false);
        assert_eq!(read(vec![resolved.clone()])?, json!([]));
        resolved["mine"] = true.into();
        resolved["checks"] = json!("FAILURE");
        let failure = read(vec![resolved])?;
        assert_ne!(failure[0]["token"], token);
        assert_eq!(failure[0]["seen"], false);
        assert_eq!(failure[0]["later"], 0);
        assert_eq!(read(vec![])?, json!([]));
        Ok(())
    }
    #[test]
    fn protocol_disabled_wrong_epoch_and_duplicate_frames() {
        let mut app = crate::service::Service::default();
        let epoch = app.call(br#"{"action":"start"}"#, false).epoch;
        let frame = |epoch: u64| {
            json!({"action":"decision_seen","token":"a".repeat(64),"epoch":epoch}).to_string()
        };
        let good = frame(epoch);
        assert!(app.decision_update(good.as_bytes()).is_some());
        assert_eq!(app.call(good.as_bytes(), false).code, "ok");
        assert!(app.decision_update(frame(0).as_bytes()).is_none());
        assert!(app.decision_update(json!({"action":"decision_later","token":"a".repeat(64),"epoch":epoch,"target":"x"}).to_string().as_bytes()).is_none());
        app.call(
            json!({"action":"restart","epoch":epoch})
                .to_string()
                .as_bytes(),
            false,
        );
        assert!(app.decision_update(good.as_bytes()).is_none());
    }
    #[test]
    #[ignore = "explicit read-only GitHub.com test using the current login"]
    fn current_github_actions() -> crate::Result<()> {
        let pin = Sha256::digest(std::fs::read(r"C:\Program Files\GitHub CLI\gh.exe")?).into();
        let d = tempfile::tempdir()?;
        let mut snapshot = super::super::pulls::query(d.path(), Some(pin))?;
        let now = std::time::UNIX_EPOCH.elapsed()?.as_secs();
        attach(d.path(), "pulls", &mut snapshot, now)?;
        let rows = snapshot["items"].as_array().unwrap();
        let decisions = snapshot["decisions"].as_array().unwrap();
        eprintln!(
            "open={} decisions={} requested={} partial={}",
            rows.len(),
            decisions.len(),
            rows.iter().filter(|r| r["requested"] == true).count(),
            snapshot["partial"]
        );
        for group in decisions {
            assert!(rows.iter().any(|r| r["url"] == group["targets"][0]["url"]
                && (r["requested"] == true || r["mine"] == true)));
        }
        assert_eq!(snapshot["partial"], false);
        Ok(())
    }
}
