//! Owner confirmation stays in Hub. No path here can reserve or start work.
use super::*;

fn milestones(plan: &Value) -> (bool, bool) {
    let merged = plan["Verified"] == true && plan["Git"] == "main" && plan["Abandoned"] != true;
    let delivered = merged
        && plan["Units"].as_object().is_some_and(|units| {
            !units.is_empty() && units.values().all(|u| u["Stage"] == "delivered")
        });
    (merged, delivered)
}

impl Binding {
    fn receipt(&self, dir: &Path, pairing: &str, ticket: &str, agent: &str) -> Result<Value> {
        let db = crate::store::control(dir)?;
        if !db.table_exists(None, "mobile_runs")? {
            return Ok(Value::Null);
        }
        let mut stmt=db.prepare("SELECT request,execution,phase,result FROM mobile_runs WHERE ticket=? ORDER BY rowid DESC LIMIT 1")?;
        let mut rows = stmt.query([ticket])?;
        let Some(row) = rows.next()? else {
            return Ok(Value::Null);
        };
        let request: String = row.get(0)?;
        let execution: Option<String> = row.get(1)?;
        let phase: String = row.get(2)?;
        let blob: Option<Vec<u8>> = row.get(3)?;
        let unknown = json!({"phase":"unknown"});
        let (Some(exec), Some(bytes)) = (execution, blob) else {
            return Ok(unknown);
        };
        let info = history::read(&request, &bytes)?;
        if !uuid(&request)
            || !uuid(&exec)
            || info["execution"] != exec
            || info["ticket"] != ticket
            || info["agent"] != agent
            || info["project"] != self.project
            || info["pairing"] != pairing
            || serde_json::from_value::<Binding>(info["binding"].clone())
                .ok()
                .as_ref()
                != Some(self)
        {
            return Ok(unknown);
        }
        let phase = match phase.as_str() {
            _ if info["unsent"].is_object() => "pending",
            "running" if history::active(&request) => "running",
            "needs_input" | "review" | "failed" | "paused" | "retryable" | "stopped" | "done"
            | "waiting" | "merge" => &phase,
            _ => "unknown",
        };
        Ok(json!({"request":request,"execution":exec,"phase":phase,
          "changed":info["changes"].as_str().is_some_and(|s|!s.trim().is_empty())}))
    }

    pub(crate) fn inspect_ticket(
        &self,
        dir: &Path,
        origin: &str,
        pairing: &str,
        key: &str,
        agent: &str,
    ) -> Result<Value> {
        let thread = id()?;
        if self.advertised() != Some(agent)
            || !access(&thread, origin)?
                .iter()
                .any(|a| a["device_id"] == self.device && a["project_id"] == self.project)
            || self.status(&thread)? != self.grant
        {
            return Err("scope".into());
        }
        let v = self.query(&thread, "context", json!({"ticket_key":key}))?;
        let ticket = field(&v, "ticket_id")?;
        if !uuid(ticket)
            || v["ticket_key"] != key
            || v["context"]["ticket"]["project_id"] != self.project
            || v["context"]["ticket"]["id"] != ticket
        {
            return Err("target changed".into());
        }
        let receipt = self.receipt(dir, pairing, ticket, agent)?;
        let plan = self
            .query(&thread, "manage", json!({"kind":"delivery_status"}))
            .unwrap_or_default();
        let (merged, delivered) = milestones(&plan["context"]["Plans"][ticket]);
        let eligible = v["state"] == "todo"
            && v["execution_id"].is_null()
            && receipt.is_null()
            && !merged
            && field(&v, "snapshot_id")
                .is_ok_and(|s| uuid(s) && Offer::check_target(self, &v, ticket, s, None).is_ok());
        if self.status(&thread)? != self.grant || self.advertised() != Some(agent) {
            return Err("changed".into());
        }
        Ok(
            json!({"state":if eligible{"confirm"}else{"existing"},"receipt":receipt,"merged":merged,"delivered":delivered,"ticketState":v["state"]}),
        )
    }
}

#[test]
fn no_delivery_from_closure_or_partial_rollout() {
    let mut v = json!({"Git":"main","Verified":true,"Units":{}});
    assert_eq!(milestones(&Value::Null), (false, false));
    assert_eq!(milestones(&v), (true, false));
    v["Units"] = json!({"one":{"Stage":"delivered"},"two":{"Stage":"built"}});
    assert_eq!(milestones(&v), (true, false));
    v["Units"]["two"]["Stage"] = json!("delivered");
    assert_eq!(milestones(&v), (true, true));
    v["Verified"] = json!(false);
    assert_eq!(milestones(&v), (false, false));
}

#[cfg(test)]
pub(super) fn exercise(o: &Offer) -> Result<()> {
    let dir = tempfile::tempdir()?;
    let b = Binding {
        project: id()?,
        device: id()?,
        repo: dir.path().to_owned(),
        remote: "demo".into(),
        target: "main".into(),
        github: 1,
        grant: id()?,
        allow_delivery: false,
        authorization: None,
    };
    let pair = id()?;
    let exec = id()?;
    let open = || crate::store::control(dir.path());
    assert!(admit(&open()?, o)?);
    let read = || b.receipt(dir.path(), &pair, &o.ticket, o.agent()?);
    assert_eq!(read()?["phase"], "unknown");
    assert!(!admit(&open()?, o)?);
    let info = json!({"project":b.project,"binding":b,"execution":exec,"agent":o.agent,"ticket":o.ticket,"pairing":pair,"changes":" M test.rs","answer":"private"});
    open()?.execute(
        "UPDATE mobile_runs SET result=?,phase='review',execution=?",
        rusqlite::params![history::seal(&o.request, &info)?, exec],
    )?;
    let r = read()?;
    assert_eq!(r["execution"], exec);
    assert_eq!(r["changed"], true);
    assert_eq!(r, read()?);
    assert_eq!(r["phase"], "review");
    assert_eq!(r["request"], o.request);
    assert!(!r.to_string().contains("private"));
    assert!(b.receipt(dir.path(), &id()?, &o.ticket, o.agent()?)?["execution"].is_null());
    assert!(b.receipt(dir.path(), &pair, &o.ticket, "other")?["execution"].is_null());
    assert!(!admit(&open()?, o)?);
    Ok(())
}
