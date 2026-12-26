//! Bound desktop dispatches only. Never infer ownership from a PID, a
//! checkout, a recent native conversation or a tool name.
use super::*;

type Reader = (String, String, Option<String>);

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

fn bound_id(value: &str) -> bool {
    uuid(value) && value != "00000000-0000-0000-0000-000000000000"
}

// This evidence belongs to a single sealed dispatch. Neither used tokens nor
// a successful later turn establish a provider balance or quota reset.
fn quota(info: &Value, agent: &str, phase: &str) -> Value {
    let codex = agent == "codex";
    let limited_at = info["quota_limited_at"]
        .as_u64()
        .filter(|&t| codex && t > 0);
    // Older versions saved the fixed failure message without its timestamp.
    // Do not match arbitrary model answers, network failures or task titles.
    let legacy = codex && matches!(phase, "retryable" | "failed") && info["summary"] == CODEX_LIMIT;
    let success_at =
        limited_at.and_then(|limit| info["last_answer"].as_u64().filter(|&t| t > limit));
    let status = if !codex {
        "unsupported"
    } else if success_at.is_some() {
        "later_success"
    } else if limited_at.is_some() || legacy {
        "limited"
    } else {
        "unknown"
    };
    json!({
        "status":status, "source":(limited_at.is_some() || legacy).then_some("codex_turn"),
        "limitedAt":limited_at, "successAt":success_at, "windows":[]
    })
}

// Project only the CLI's approved counters and timestamps. A missing field or
// unsupported CLI is different from a valid but empty journal.
fn activity_summary(value: &Value) -> Option<Value> {
    let timestamp = |key: &str| {
        let text = value[key].as_str()?;
        if text == "0001-01-01T00:00:00Z" {
            return Some(0);
        }
        let t = time::OffsetDateTime::parse(text, &time::format_description::well_known::Rfc3339)
            .ok()?
            .unix_timestamp();
        (t > 0).then_some(t)
    };
    let observed = timestamp("last_observed")?;
    let receipt = timestamp("last_receipt")?;
    let pending = value["pending"].as_u64()?;
    let sequence = value["sequence"].as_u64()?;
    if pending > 512
        || (observed == 0) != (sequence == 0)
        || (observed == 0 && (receipt != 0 || pending != 0))
    {
        return None;
    }
    Some(json!({"observed":observed,"receipt":receipt,"pending":pending}))
}

// A dispatch can have older receipts even when its recorded launch disabled
// hooks. Neither the Hub connection nor a task receipt proves Hook activity.
fn hook_status(item: &Value) -> &'static str {
    let activity = &item["activity"];
    if item["hooksDisabled"] == true {
        "disabled"
    } else if activity["observed"].as_u64().unwrap_or(0) == 0 {
        "idle"
    } else if activity["pending"] == 0 && activity["receipt"].as_u64().unwrap_or(0) > 0 {
        "confirmed"
    } else {
        "pending"
    }
}

impl Binding {
    fn activity_status(&self, native: &str) -> Result<Value> {
        client(
            native,
            &[
                "--device",
                &self.device,
                "--project",
                &self.project,
                "activity",
                "status",
            ],
            Value::Null,
        )
    }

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
        self.instances_with(db, pairing, projects, Self::snapshot, Self::activity_status)
    }

    // Keep the existing identity and sealed execution checks common to both
    // views. The overview also needs the verified delivery pointer and branch.
    fn records(
        &self,
        db: &rusqlite::Connection,
        pairing: &str,
        projects: Option<&[String]>,
        overview: bool,
    ) -> Result<Vec<(Binding, Option<Reader>, Value)>> {
        let mut records = vec![];
        if db.table_exists(None, "mobile_runs")? {
            let mut query = db.prepare(
                "SELECT request,ticket,execution,phase,turn,result FROM mobile_runs
                 WHERE execution IS NOT NULL AND result IS NOT NULL ORDER BY rowid DESC LIMIT ?",
            )?;
            let mut rows = query.query([if overview { -1 } else { 100 }])?;
            while let Some(row) = rows.next()? {
                // Incomplete rows must neither take down other projects' views
                // nor provide an identity for a Hub or local activity lookup.
                let (Ok(request), Ok(ticket), Ok(execution), Ok(phase), Ok(turn), Ok(blob)) = (
                    row.get_ref(0)?.as_str(),
                    row.get_ref(1)?.as_str(),
                    row.get_ref(2)?.as_str(),
                    row.get_ref(3)?.as_str(),
                    row.get::<_, u32>(4),
                    row.get_ref(5)?.as_blob(),
                ) else {
                    continue;
                };
                if ![request, ticket, execution].into_iter().all(bound_id) {
                    continue;
                }
                let Ok(info) = history::read(request, blob) else {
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
                                .all(bound_id) =>
                    {
                        let native = info["session"].as_str().filter(|&s| {
                            agent == "codex"
                                && bound_id(s)
                                && s != client
                                && s != session
                                && !s.bytes().any(|b| b.is_ascii_uppercase())
                        });
                        Some((
                            client.to_owned(),
                            session.to_owned(),
                            native.map(str::to_owned),
                        ))
                    }
                    _ => None,
                };
                if route.is_none() && owner != *self {
                    continue;
                }
                let mut item = json!({
                    "project": owner.project,
                    "request": request, "execution": execution, "ticket": ticket, "key": key,
                    "phase":phase, "turn":turn,"agent":agent,
                    "started":info["started"].as_u64(), "lastAnswer":info["last_answer"].as_u64(),
                    "version": version, "profileChanged":version.is_some() && version!=profile_version(agent),
                    "session":reference(request,&info["session"]), "worktree":reference(request,&info["checkout"]),
                    "pendingReceipt":info["unsent"].is_object(),
                    "hooksDisabled": info["hooks_disabled"].as_bool(), "activity":null,
                    "hub": null
                });
                item["quota"] = quota(&info, agent, phase);
                if overview {
                    item["blocked"] = json!(info["blocked"] == true);
                    item["branch"] = json!(info["branch"].as_str());
                    item["head"] = json!(info["packet"]["head"].as_str());
                    item["prUrl"] = json!(info["packet"]["url"].as_str());
                    item["hubSession"] = json!(route.as_ref().map(|r| &r.1));
                    // This is private join material, never part of a view.
                    // Require the sealed pairing, native ID and execution,
                    // independently of the activity stream's availability.
                    if agent == "codex"
                        && ticket.is_some()
                        && info["pairing"] == pairing
                        && let Some(native) = info["session"].as_str().filter(|s| {
                            bound_id(s) && info["hub_session"] != *s && info["client"] != *s
                        })
                    {
                        item["meterKey"] =
                            json!(format!("{:x}", sha2::Sha256::digest(native.as_bytes())));
                    }
                }
                records.push((owner, route, item));
            }
        }
        Ok(records)
    }

    pub(crate) fn session_sources(
        &self,
        db: &rusqlite::Connection,
        pairing: &str,
        projects: Option<&[String]>,
    ) -> Result<Value> {
        let records = self.records(db, pairing, projects, true)?;
        let mut readers = std::collections::BTreeMap::new();
        let mut items = vec![];
        for (owner, route, item) in records {
            if owner == *self {
                items.push(item);
            }
            if let Some((client, session, _)) = route {
                readers
                    .entry(owner.project.clone())
                    .or_insert((owner, client, session));
            }
        }
        let mut sources = vec![];
        let mut partial = projects.is_some_and(|p| p.iter().any(|id| !readers.contains_key(id)));
        let begun = std::time::Instant::now();
        for (_, (owner, client, session)) in readers {
            if begun.elapsed() > Duration::from_secs(30) {
                partial = true;
                break;
            }
            // Use one existing reader per project. Never register another
            // session, switch profiles or query an Owner browser endpoint.
            if owner.status_for(&client, Some(&session)).ok().as_ref() != Some(&owner.grant) {
                partial = true;
                continue;
            }
            let mut rows = vec![];
            loop {
                let page = owner.query(
                    &client,
                    "manage",
                    json!({
                        "kind":"activity_snapshot","task":{"limit":100,"offset":rows.len()}
                    }),
                );
                let Some(response) = page.ok().filter(|v| v["session_id"] == session) else {
                    partial = true;
                    break;
                };
                let context = &response["context"];
                let (Some(items), Some(total)) =
                    (context["items"].as_array(), context["total"].as_u64())
                else {
                    partial = true;
                    break;
                };
                rows.extend(items.iter().cloned());
                if rows.len() as u64 >= total {
                    let mut source =
                        json!({"project":owner.project,"repo":owner.name(),"items":rows});
                    // An authorized Hub may have collaboration history but
                    // no hook feed. Verify existing sessions only, never
                    // invent activity or a contact timestamp for them.
                    if owner == *self && items.iter().any(|r| r["hubSession"].is_string()) {
                        let mut cursor = Value::Null;
                        let mut history = serde_json::Map::new();
                        loop {
                            if begun.elapsed() > Duration::from_secs(30) {
                                partial = true;
                                break;
                            }
                            let mut body = json!({"history_page":"sessions"});
                            if !cursor.is_null() {
                                body["after_session"] = cursor.clone()
                            }
                            let Ok(page) = owner.query(&client, "history", body) else {
                                partial = true;
                                break;
                            };
                            let Some(list) = page["context"]["sessions"]
                                .as_array()
                                .filter(|_| page["session_id"] == session)
                            else {
                                partial = true;
                                break;
                            };
                            for h in list {
                                if let Some(id) = h["id"].as_str().filter(|s| {
                                    bound_id(s) && items.iter().any(|r| r["hubSession"] == *s)
                                }) {
                                    history.insert(id.to_owned(), h["ended_at"].clone());
                                }
                            }
                            let next = &page["context"]["next_after_session"];
                            if next.is_null() {
                                break;
                            }
                            if !next
                                .as_str()
                                .is_some_and(|s| bound_id(s) && s > cursor.as_str().unwrap_or(""))
                            {
                                partial = true;
                                break;
                            }
                            cursor = next.clone();
                        }
                        source["history"] = Value::Object(history);
                    }
                    // Project-scoped metadata from the same overview used by bind().
                    // Only the validated event projection reaches the webview.
                    if begun.elapsed() < Duration::from_secs(30)
                        && let Ok(v) = owner.query(&client, "overview", json!({}))
                        && v["session_id"] == session
                        && v["context"]["ID"] == owner.project
                        && v["context"]["Repository"]["id"] == owner.github
                    {
                        source["keys"] = v["context"]["TicketKeys"].clone();
                        source["changes"] = v["context"]["Recent"].clone();
                        source["github"] = json!(owner.github);
                    } else {
                        partial = true;
                    }
                    if owner.status_for(&client, Some(&session)).ok().as_ref() == Some(&owner.grant)
                    {
                        sources.push(source);
                    } else {
                        partial = true;
                    }
                    break;
                }
                if items.is_empty() || begun.elapsed() > Duration::from_secs(30) {
                    partial = true;
                    break;
                }
            }
        }
        Ok(
            json!({"project":self.project,"device":self.device,"repo":self.name(),
            "scope":reference(pairing,&json!(self.grant)), "items":items, "sources":sources,
            "partial":partial}),
        )
    }

    fn instances_with(
        &self,
        db: &rusqlite::Connection,
        pairing: &str,
        projects: Option<&[String]>,
        fetch: impl Fn(&Binding, &str, &str) -> Result<Value>,
        activity: impl Fn(&Binding, &str) -> Result<Value>,
    ) -> Result<Value> {
        let records = self.records(db, pairing, projects, false)?;
        // Release the SQLite read before network I/O. Use the newest eligible
        // reader once per project. Never retry under an older grant or thread.
        let mut pages = std::collections::HashMap::new();
        let mut items = vec![];
        for (owner, route, mut item) in records {
            if let Some((client, session, native)) = route {
                let extra = pages.len() - usize::from(pages.contains_key(&self.project));
                let checking = !pages.contains_key(&owner.project) && (owner == *self || extra < 3);
                if checking {
                    let page = match fetch(&owner, &client, &session) {
                        Ok(page) => Some(page),
                        Err(e) if owner == *self => return Err(e),
                        Err(_) => None,
                    };
                    pages.insert(owner.project.clone(), (owner.clone(), page));
                }
                if let Some((reader, Some(page))) = pages.get(&owner.project)
                    && *reader == owner
                {
                    item["hub"] = owner
                        .observation(
                            page,
                            &session,
                            field(&item, "agent")?,
                            field(&item, "ticket")?,
                            field(&item, "execution")?,
                        )
                        .unwrap_or(Value::Null);
                    // Only the just-verified dispatch's own tool session. The
                    // Client reader and the tool have different native IDs.
                    if checking
                        && (owner == *self || !item["hub"].is_null())
                        && let Some(native) = native
                        && let Ok(raw) = activity(&owner, &native)
                        && let Some(summary) = activity_summary(&raw)
                    {
                        item["activity"] = summary;
                    }
                }
            }
            if owner == *self || !item["hub"].is_null() {
                item["hookStatus"] = json!(hook_status(&item));
                items.push(item);
            }
        }
        // A successful secondary lookup cannot vouch for the active project's status.
        Ok(json!({"project":self.project,"items":items,
            "refreshed":pages.get(&self.project).is_some_and(|(_,page)|page.is_some())}))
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
            authorization: None,
        })
    }

    #[test]
    fn quota_only_reports_scoped_codex_failure_evidence() {
        let mut info = json!({"summary":CODEX_LIMIT,"last_answer":100,"used_tokens":1000,
            "answer":"private","account":"private","reset":101});
        assert_eq!(quota(&info, "codex", "review")["status"], "unknown");
        let legacy = quota(&info, "codex", "retryable");
        assert_eq!(
            legacy,
            json!({"status":"limited","source":"codex_turn","limitedAt":null,"successAt":null,"windows":[]})
        );
        info["summary"] = json!("connection unavailable");
        assert_eq!(quota(&info, "codex", "failed")["status"], "unknown");
        info["quota_limited_at"] = json!(110);
        assert_eq!(quota(&info, "codex", "retryable")["status"], "limited");
        info["last_answer"] = json!(120);
        let later = quota(&info, "codex", "review");
        assert_eq!(
            later,
            json!({"status":"later_success","source":"codex_turn","limitedAt":110,"successAt":120,"windows":[]})
        );
        assert_eq!(
            quota(&info, "dsh", "failed"),
            json!({"status":"unsupported","source":null,"limitedAt":null,"successAt":null,"windows":[]})
        );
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
        assert_eq!(rows["items"][0]["hookStatus"], "idle");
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
    fn instances_hook_status_uses_only_this_dispatch_and_its_journal() {
        let state = |disabled: Value, activity: Value| {
            hook_status(&json!({"hooksDisabled": disabled, "activity": activity,
                "pendingReceipt":true, "hub":{"connection":"connected"}}))
        };
        let empty = json!({"observed":0,"receipt":0,"pending":0});
        let confirmed = json!({"observed":2,"receipt":3,"pending":0});
        let pending = json!({"observed":4,"receipt":3,"pending":1});
        assert_eq!(state(Value::Null, Value::Null), "idle");
        assert_eq!(state(json!(false), empty), "idle");
        assert_eq!(state(json!(false), confirmed.clone()), "confirmed");
        assert_eq!(state(Value::Null, pending.clone()), "pending");
        assert_eq!(state(json!(true), confirmed), "disabled");
        assert_eq!(state(json!(true), pending), "disabled");
        assert_eq!(state(json!(true), Value::Null), "disabled");
        let no_receipt = json!({"observed":2,"receipt":0,"pending":0});
        assert_eq!(state(json!(false), no_receipt), "pending");
    }

    #[test]
    fn instances_activity_empty_unavailable_pending_and_receipt() {
        let zero = "0001-01-01T00:00:00Z";
        let mut raw = json!({"sequence":0,"last_observed":zero,"last_receipt":zero,
            "pending":0,"unexpected":"private"});
        assert_eq!(
            activity_summary(&raw),
            Some(json!({"observed":0,"receipt":0,"pending":0}))
        );
        assert!(activity_summary(&json!({})).is_none());
        raw["pending"] = json!(1);
        assert!(activity_summary(&raw).is_none());
        raw["sequence"] = json!(1);
        raw["last_observed"] = json!("2026-01-01T00:00:00Z");
        assert_eq!(activity_summary(&raw).unwrap()["pending"], 1);
        raw["last_receipt"] = json!("2026-01-01T00:00:01Z");
        raw["pending"] = json!(0);
        assert_eq!(activity_summary(&raw).unwrap()["receipt"], 1767225601);
        raw["last_receipt"] = json!("invalid");
        assert!(activity_summary(&raw).is_none());
    }

    #[test]
    fn instances_isolate_paired_projects_after_reopen_and_revocation() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let db = crate::store::control(dir.path())?;
        let a = binding()?;
        let b = Binding {
            device: a.device.clone(),
            ..binding()?
        };
        let pairing = id()?;
        let other_pair = id()?;
        let projects = [a.project.clone(), b.project.clone()];
        let natives = [id()?, id()?];
        let mut readers = vec![];
        let mut active = vec![];
        let nil = "00000000-0000-0000-0000-000000000000";
        for (owner, pair, execution) in [
            (&a, &pairing, id()?),
            (&b, &pairing, id()?),
            (&b, &other_pair, id()?),
            (&b, &pairing, nil.to_owned()),
        ] {
            let client = id()?;
            let session = id()?;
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
                    "session":natives[usize::from(owner==&b)],"hooks_disabled":owner==&a,
                    "quota_limited_at":(owner==&b).then_some(123456789),
                    "checkout":"same-private-worktree",
                    "execution":execution,"project":owner.project,"agent":"codex","ticket":offer.ticket,
                }),
            )?;
            db.execute(
                "UPDATE mobile_runs SET execution=?,result=?,pid=1,phase='running' WHERE request=?",
                rusqlite::params![execution, sealed, offer.request],
            )?;
            if pair == &pairing && execution != nil {
                active.push(history::Active::new(&offer.request));
                let page = json!({"items":[{"agent":"codex","device_id":owner.device,
                "received_at":"2026-01-01T12:00:00Z","expired":false,
                "bindings":[{"project_id":owner.project,"session_id":session,"tickets":[{
                    "ticket_id":offer.ticket,"execution_id":execution,"current":true
                }]}]}]});
                readers.push((owner, client, session, page));
            }
        }
        db.execute(
            "INSERT INTO mobile_runs(request,ticket,execution,phase,pid,result)
             SELECT ?,NULL,execution,phase,pid,result FROM mobile_runs LIMIT 1",
            [id()?],
        )?;
        let report_path = dir.path().join("authorized.jsonl");
        crate::meter::tests::fixture(&report_path, &natives[0])?;
        let imported =
            crate::meter::execute(dir.path(), &json!({"action":"import"}), Some(&report_path))?;
        let private = a.session_sources(&db, &pairing, None)?;
        assert_eq!(private["items"][0]["meterKey"], imported["session"]);
        assert!(!private.to_string().contains(&natives[0]));
        assert_eq!(
            a.session_sources(&db, &other_pair, None)?["items"],
            json!([])
        );
        assert!(
            !a.instances(&db, &pairing, None)?
                .to_string()
                .contains("meterKey")
        );
        let fetch = |binding: &Binding, client: &str, session: &str| {
            let (_, _, _, page) = readers
                .iter()
                .find(|(owner, c, s, _)| *owner == binding && c == client && s == session)
                .expect("must reuse the exact original reader");
            Ok(page.clone())
        };
        let activity = |owner: &Binding, native: &str| {
            assert_eq!(native, natives[usize::from(owner == &b)]);
            Ok(json!({"sequence":1,"last_observed":"2026-01-01T00:00:00Z",
                "last_receipt":"0001-01-01T00:00:00Z","pending":1,"ignored":native}))
        };
        let mut before = a.instances_with(&db, &pairing, Some(&projects), fetch, activity)?;
        for item in before["items"].as_array_mut().unwrap() {
            assert_eq!(item["phase"], "running");
            item["phase"] = json!("unknown");
        }
        drop(active);
        drop(db);
        let db = rusqlite::Connection::open_with_flags(
            crate::names::db_path(dir.path()),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?;
        let online = a.instances_with(&db, &pairing, Some(&projects), fetch, activity)?;
        assert_eq!(online, before);
        assert_eq!(online["items"].as_array().unwrap().len(), 2);
        assert_eq!(online["items"][0]["project"], b.project);
        assert_eq!(online["items"][1]["project"], a.project);
        assert_eq!(online["items"][0]["quota"]["limitedAt"], 123456789);
        assert_eq!(online["items"][1]["quota"]["status"], "unknown");
        for (row, (_, _, _, page)) in online["items"]
            .as_array()
            .unwrap()
            .iter()
            .zip(readers.iter().rev())
        {
            assert_eq!(row["phase"], "unknown");
            let ticket = &page["items"][0]["bindings"][0]["tickets"][0];
            assert_eq!(row["execution"], ticket["execution_id"]);
            assert_eq!(row["ticket"], ticket["ticket_id"]);
        }
        assert!(!online.to_string().contains("same-private-worktree"));
        assert_eq!(online["items"][0]["activity"]["pending"], 1);
        assert_eq!(online["items"][0]["hookStatus"], "pending");
        assert_eq!(online["items"][1]["hooksDisabled"], true);
        assert_eq!(online["items"][1]["hookStatus"], "disabled");
        for id in &natives {
            assert!(!online.to_string().contains(id));
        }
        for (_, client, session, _) in &readers {
            assert!(!online.to_string().contains(client));
            assert!(!online.to_string().contains(session));
        }
        let authorized_only = |owner: &Binding, native: &str| {
            assert!(owner == &a);
            activity(owner, native)
        };
        let denied = a.instances_with(
            &db,
            &pairing,
            Some(&projects),
            |owner, c, s| {
                if owner == &b {
                    return Err("revoked".into());
                }
                fetch(owner, c, s)
            },
            authorized_only,
        )?;
        assert_eq!(denied["items"], json!([online["items"][1]]));
        assert!(denied["items"][0]["quota"]["limitedAt"].is_null());
        assert!(!denied.to_string().contains(&b.project));
        let revoked = a.instances_with(
            &db,
            &pairing,
            Some(&projects[..1]),
            |owner, c, s| {
                assert!(owner == &a);
                fetch(owner, c, s)
            },
            authorized_only,
        )?;
        assert_eq!(denied, revoked);
        let changed = Binding {
            grant: id()?,
            ..a.clone()
        };
        let replaced = changed.instances_with(&db, &pairing, Some(&projects), fetch, activity)?;
        assert_eq!(replaced["items"], json!([online["items"][0]]));
        assert_eq!(replaced["refreshed"], false);
        let local = a.instances(&db, &pairing, None)?;
        assert!(local["items"][0]["activity"].is_null());
        assert!(!local.to_string().contains(&b.project));
        let switched = b.instances(&db, &pairing, None)?;
        assert_eq!(switched["items"].as_array().unwrap().len(), 1);
        assert_eq!(
            switched["items"][0]["execution"],
            online["items"][0]["execution"]
        );
        assert!(!switched.to_string().contains(&a.project));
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
