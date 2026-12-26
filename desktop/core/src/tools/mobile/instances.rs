//! Bound desktop dispatches only. Never infer ownership from a PID, a
//! checkout, a recent native conversation or a tool name.
use super::*;

pub(super) fn profile_version(agent: &str) -> Option<&'static str> {
    super::super::ALL
        .into_iter()
        .chain([Tool::Grok])
        .find(|t| t.name() == agent)?
        .profile()
        .map(|p| p.0)
}

fn reference(request: &str, value: &Value) -> Option<String> {
    let v = value.as_str().filter(|v| !v.is_empty())?;
    let digest = sha2::Sha256::digest(format!("deck/instance/v1/{request}/{v}"));
    Some(format!("{digest:x}")[..16].to_owned())
}

impl Binding {
    fn observation(
        &self,
        snapshot: &Value,
        agent: &str,
        ticket: &str,
        execution: &str,
    ) -> Option<Value> {
        let mut matches = snapshot["items"].as_array()?.iter().filter(|item| {
            item["device_id"] == self.device
                && item["agent"] == agent
                && item["child_id"].as_str().is_none_or(str::is_empty)
                && item["bindings"].as_array().is_some_and(|bindings| {
                    bindings.iter().any(|b| {
                        b["project_id"] == self.project
                            && b["tickets"].as_array().is_some_and(|tickets| {
                                tickets.iter().any(|t| {
                                    t["ticket_id"] == ticket
                                        && t["execution_id"] == execution
                                        && t["current"] == true
                                })
                            })
                    })
                })
        });
        let item = matches.next()?;
        if matches.next().is_some() {
            return None;
        }
        let received = item["received_at"].as_str()?;
        let time =
            time::OffsetDateTime::parse(received, &time::format_description::well_known::Rfc3339)
                .ok()?;
        if time.unix_timestamp() <= 0 {
            return None;
        }
        let expired = item["expired"] != false;
        let connection = match item["connection"].as_str() {
            Some(c @ ("connected" | "disconnected")) if !expired => c,
            _ => "unknown",
        };
        Some(json!({"received": received, "expired": expired, "connection": connection}))
    }

    pub(crate) fn instances(&self, db: &rusqlite::Connection, refresh: bool) -> Result<Value> {
        let snapshot = if refresh {
            let client = id()?;
            if self.status(&client)? != self.grant {
                return Ok(Value::Null);
            }
            let response = self.query(
                &client,
                "manage",
                json!({
                    "kind":"activity_snapshot","task":{"device_id":self.device,"limit":10}
                }),
            )?;
            response["context"].clone()
        } else {
            Value::Null
        };
        let binding = serde_json::to_value(self)?;
        let mut items = vec![];
        if db.table_exists(None, "mobile_runs")? {
            let mut query = db.prepare(
                "SELECT request,ticket,execution,phase,turn,result FROM mobile_runs
                 WHERE execution IS NOT NULL AND result IS NOT NULL ORDER BY rowid DESC LIMIT 100",
            )?;
            let mut rows = query.query([])?;
            while let Some(row) = rows.next()? {
                let request = row.get_ref(0)?.as_str()?;
                let ticket = row.get_ref(1)?.as_str()?;
                let execution = row.get_ref(2)?.as_str()?;
                let phase = row.get_ref(3)?.as_str()?;
                let turn: u32 = row.get(4)?;
                if ![request, ticket, execution].into_iter().all(uuid) {
                    continue;
                }
                let Ok(info) = history::read(request, row.get_ref(5)?.as_blob()?) else {
                    continue;
                };
                if info["binding"] != binding
                    || info["project"] != self.project
                    || info["execution"] != execution
                    || (!info["ticket"].is_null() && info["ticket"] != ticket)
                {
                    continue;
                }
                // Older sealed records did not bind the ticket UUID. Keep their
                // local facts but never join Hub observations using an unsealed ID.
                let ticket = info["ticket"].as_str();
                let Some(agent @ ("codex" | "dsh" | "agy" | "grok" | "codebuddy")) =
                    info["agent"].as_str()
                else {
                    continue;
                };
                let phase = match phase {
                    "running" if history::active(request) => "running",
                    "paused" | "stopped" | "retryable" | "needs_input" | "waiting" | "merge"
                    | "review" | "done" | "failed" => phase,
                    _ => "unknown",
                };
                let version = info["checked_version"].as_str().filter(|s| {
                    s.len() <= 32
                        && s.bytes()
                            .all(|c| c.is_ascii_alphanumeric() || b".-".contains(&c))
                });
                let key = info["key"].as_str().filter(|s| {
                    s.len() <= 48
                        && s.bytes()
                            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == b'-')
                });
                items.push(json!({
                    "request": request, "execution": execution, "ticket": ticket, "key": key,
                    "phase":phase, "turn":turn,"agent":agent,
                    "started":info["started"].as_u64(), "lastAnswer":info["last_answer"].as_u64(),
                    "version": version, "profileChanged":version.is_some() && version!=profile_version(agent),
                    "session":reference(request,&info["session"]), "worktree":reference(request,&info["checkout"]),
                    "pendingReceipt":info["unsent"].is_object(),
                    "hub": ticket.and_then(|id| self.observation(&snapshot,agent,id,execution))
                }));
            }
        }
        Ok(json!({"project":self.project,"items":items,"refreshed":snapshot["items"].is_array()}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn binding() -> Result<Binding> {
        Ok(Binding {
            repo: "private-directory".into(),
            remote: "private-remote".into(),
            device: id()?,
            project: id()?,
            grant: id()?,
            target: "main".into(),
            github: 1,
            allow_delivery: false,
        })
    }

    #[test]
    fn instances_isolate_grants_and_ignore_pid_and_session_reuse() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("runs.sqlite");
        let db = rusqlite::Connection::open(&path)?;
        let a = binding()?;
        let b = binding()?;
        for owner in [&a, &b, &a] {
            let offer = Offer {
                request: id()?,
                ticket: id()?,
                snapshot: id()?,
                version: 1,
                sequence: 0,
                reply: None,
                delivery: false,
                agent: "codex".into(),
            };
            admit(&db, &offer)?;
            let exec = id()?;
            let sealed = history::seal(
                &offer.request,
                &json!({
                    "binding":owner,"execution":exec,"project":owner.project,"agent":"codex","ticket":offer.ticket,
                    "session":"private-session","checkout":"private-directory","answer":"private-answer",
                    "checked_version":"0.0.1","last_answer":100,"unsent":{"summary":"private-summary"}
                }),
            )?;
            db.execute(
                "UPDATE mobile_runs SET pid=1,execution=?,phase='running',result=? WHERE request=?",
                rusqlite::params![exec, sealed, offer.request],
            )?;
        }
        let rows = a.instances(&db, false)?;
        assert_eq!(rows["items"].as_array().unwrap().len(), 2);
        assert_eq!(rows["items"][0]["phase"], "unknown");
        assert_eq!(rows["items"][0]["profileChanged"], true);
        assert_eq!(rows["items"][0]["pendingReceipt"], true);
        assert_ne!(rows["items"][0]["session"], rows["items"][1]["session"]);
        assert!(!rows.to_string().contains("private-"));
        assert!(!rows.to_string().contains(&b.project));
        drop(db);
        let reopened = rusqlite::Connection::open_with_flags(
            path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?;
        assert_eq!(rows, a.instances(&reopened, false)?);
        let mut changed = a.clone();
        changed.grant = id()?;
        assert_eq!(changed.instances(&reopened, false)?["items"], json!([]));
        Ok(())
    }

    #[test]
    fn instances_require_one_exact_current_hub_binding() -> Result<()> {
        let a = binding()?;
        let entry = json!({"agent":"codex","device_id":a.device,"expired":false,"connection":"disconnected",
             "received_at":"2026-01-01T12:00:00Z",
             "bindings":[{"project_id":a.project,"tickets":[{"ticket_id":"t","execution_id":"e","current":true}]}]});
        let mut snapshot = json!({"items":[entry]});
        let observe = |value: &Value| a.observation(value, "codex", "t", "e");
        assert_eq!(observe(&snapshot).unwrap()["connection"], "disconnected");
        snapshot["items"][0]["expired"] = json!(true);
        assert_eq!(observe(&snapshot).unwrap()["connection"], "unknown");
        assert!(a.observation(&snapshot, "codex", "t", "other").is_none());
        assert!(observe(&json!({"items":[entry,entry]})).is_none());
        snapshot["items"][0]["child_id"] = json!(id()?);
        assert!(observe(&snapshot).is_none());
        Ok(())
    }
}
