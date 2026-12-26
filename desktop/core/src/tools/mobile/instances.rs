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
        session: &str,
        agent: &str,
        ticket: &str,
        execution: &str,
    ) -> Option<Value> {
        let mut matches = snapshot["items"].as_array()?.iter().filter(|item| {
            item["device_id"] == self.device
                && item["agent"] == agent
                && (item["child_id"].is_null() || item["child_id"] == "")
                && item["bindings"].as_array().is_some_and(|bindings| {
                    bindings.iter().any(|b| {
                        b["project_id"] == self.project
                            && b["session_id"] == session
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

    fn snapshot(&self, client: &str, session: &str) -> Result<Value> {
        if self.status_for(client, Some(session))? != self.grant {
            return Err("authorization changed".into());
        }
        let response = self.query(
            client,
            "manage",
            json!({"kind":"activity_snapshot","task":{"device_id":self.device,"limit":100}}),
        )?;
        if response["session_id"] != session || !response["context"]["items"].is_array() {
            return Err("snapshot unavailable".into());
        }
        Ok(response["context"].clone())
    }

    pub(crate) fn instances(
        &self,
        db: &rusqlite::Connection,
        pairing: &str,
        projects: Option<&[String]>,
    ) -> Result<Value> {
        self.instances_with(db, pairing, projects, Self::snapshot)
    }

    fn instances_with(
        &self,
        db: &rusqlite::Connection,
        pairing: &str,
        projects: Option<&[String]>,
        fetch: impl Fn(&Binding, &str, &str) -> Result<Value>,
    ) -> Result<Value> {
        let mut records = vec![];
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
                let Ok(owner) = serde_json::from_value::<Binding>(info["binding"].clone()) else {
                    continue;
                };
                if owner.device != self.device
                    || (owner.project == self.project && owner != *self)
                    || (owner != *self && projects.is_none())
                    || (!info["pairing"].is_null() && info["pairing"] != pairing)
                    || info["project"] != owner.project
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
                // Only a Client identity recorded by this pairing after a successful
                // Hub start can be reused. A fresh native ID would create a session.
                let route = match (info["client"].as_str(), info["hub_session"].as_str()) {
                    (Some(client), Some(session))
                        if ticket.is_some()
                            && info["pairing"] == pairing
                            && projects.is_some_and(|p| p.contains(&owner.project))
                            && [client, session, &owner.device, &owner.project, &owner.grant]
                                .into_iter()
                                .all(|s| {
                                    uuid(s) && s != "00000000-0000-0000-0000-000000000000"
                                }) =>
                    {
                        Some((client.to_owned(), session.to_owned()))
                    }
                    _ => None,
                };
                if route.is_none() && owner != *self {
                    continue;
                }
                let item = json!({
                    "project": owner.project,
                    "request": request, "execution": execution, "ticket": ticket, "key": key,
                    "phase":phase, "turn":turn,"agent":agent,
                    "started":info["started"].as_u64(), "lastAnswer":info["last_answer"].as_u64(),
                    "version": version, "profileChanged":version.is_some() && version!=profile_version(agent),
                    "session":reference(request,&info["session"]), "worktree":reference(request,&info["checkout"]),
                    "pendingReceipt":info["unsent"].is_object(),
                    "hub": null
                });
                records.push((owner, route, item));
            }
        }
        // Release the SQLite read before network I/O. Use the newest eligible
        // reader once per project. Never retry under an older grant or thread.
        let mut pages = std::collections::HashMap::new();
        let mut items = vec![];
        for (owner, route, mut item) in records {
            if let Some((client, session)) = route {
                let extra = pages.len() - usize::from(pages.contains_key(&self.project));
                if !pages.contains_key(&owner.project) && (owner == *self || extra < 3) {
                    let page = match fetch(&owner, &client, &session) {
                        Ok(page) => Some(page),
                        Err(e) if owner == *self => return Err(e),
                        Err(_) => None,
                    };
                    pages.insert(owner.project.clone(), (owner.clone(), page));
                }
                if let Some((reader, Some(page))) = pages.get(&owner.project)
                    && *reader == owner
                    && let Some(hub) = owner.observation(
                        page,
                        &session,
                        field(&item, "agent")?,
                        field(&item, "ticket")?,
                        field(&item, "execution")?,
                    )
                {
                    item["hub"] = hub;
                }
            }
            if owner == *self || !item["hub"].is_null() {
                items.push(item);
            }
        }
        Ok(json!({"project":self.project,"items":items,
            "refreshed":pages.values().any(|(_,page)|page.is_some())}))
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
        let rows = a.instances(&db, "local", None)?;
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
        assert_eq!(rows, a.instances(&reopened, "local", None)?);
        let mut changed = a.clone();
        changed.grant = id()?;
        assert_eq!(
            changed.instances(&reopened, "local", None)?["items"],
            json!([])
        );
        Ok(())
    }

    #[test]
    fn instances_only_query_original_pairing_and_authorized_projects() -> Result<()> {
        let db = rusqlite::Connection::open_in_memory()?;
        let a = binding()?;
        let b = Binding {
            device: a.device.clone(),
            ..binding()?
        };
        let pairing = id()?;
        let other_pair = id()?;
        let projects = [a.project.clone(), b.project.clone()];
        let mut readers = vec![];
        for (owner, pair) in [(&a, &pairing), (&b, &pairing), (&b, &other_pair)] {
            let client = id()?;
            let session = id()?;
            let execution = id()?;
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
            let sealed = history::seal(
                &offer.request,
                &json!({
                    "pairing":pair,"binding":owner,"client":client,"hub_session":session,
                    "execution":execution,"project":owner.project,"agent":"codex","ticket":offer.ticket,
                }),
            )?;
            db.execute(
                "UPDATE mobile_runs SET execution=?,result=? WHERE request=?",
                rusqlite::params![execution, sealed, offer.request],
            )?;
            if pair == &pairing {
                let page = json!({"items":[{"agent":"codex","device_id":owner.device,
                "received_at":"2026-01-01T12:00:00Z","expired":false,
                "bindings":[{"project_id":owner.project,"session_id":session,"tickets":[{
                    "ticket_id":offer.ticket,"execution_id":execution,"current":true
                }]}]}]});
                readers.push((owner, client, session, page));
            }
        }
        let fetch = |binding: &Binding, client: &str, session: &str| {
            let (_, _, _, page) = readers
                .iter()
                .find(|(owner, c, s, _)| *owner == binding && c == client && s == session)
                .expect("must reuse the exact original reader");
            Ok(page.clone())
        };
        let online = a.instances_with(&db, &pairing, Some(&projects), fetch)?;
        assert_eq!(online["items"].as_array().unwrap().len(), 2);
        assert_eq!(online["items"][0]["project"], b.project);
        for (_, client, session, _) in &readers {
            assert!(!online.to_string().contains(client));
            assert!(!online.to_string().contains(session));
        }
        let denied = a.instances_with(&db, &pairing, Some(&projects), |owner, c, s| {
            if owner == &b {
                return Err("revoked".into());
            }
            fetch(owner, c, s)
        })?;
        assert!(!denied.to_string().contains(&b.project));
        let revoked = a.instances_with(&db, &pairing, Some(&projects[..1]), |owner, c, s| {
            assert!(owner == &a);
            fetch(owner, c, s)
        })?;
        assert_eq!(denied, revoked);
        assert!(
            !a.instances(&db, &pairing, None)?
                .to_string()
                .contains(&b.project)
        );
        Ok(())
    }

    #[test]
    fn instances_require_one_exact_current_hub_binding() -> Result<()> {
        let a = binding()?;
        let entry = json!({"agent":"codex","device_id":a.device,"expired":false,"connection":"disconnected",
             "received_at":"2026-01-01T12:00:00Z",
             "bindings":[{"project_id":a.project,"session_id":"s","tickets":[{"ticket_id":"t","execution_id":"e","current":true}]}]});
        let mut snapshot = json!({"items":[entry]});
        let observe = |value: &Value| a.observation(value, "s", "codex", "t", "e");
        assert_eq!(observe(&snapshot).unwrap()["connection"], "disconnected");
        snapshot["items"][0]["expired"] = json!(true);
        assert_eq!(observe(&snapshot).unwrap()["connection"], "unknown");
        assert!(
            a.observation(&snapshot, "s", "codex", "t", "other")
                .is_none()
        );
        assert!(
            a.observation(&snapshot, "other", "codex", "t", "e")
                .is_none()
        );
        assert!(observe(&json!({"items":[entry,entry]})).is_none());
        snapshot["items"][0]["child_id"] = json!(id()?);
        assert!(observe(&snapshot).is_none());
        Ok(())
    }
}
