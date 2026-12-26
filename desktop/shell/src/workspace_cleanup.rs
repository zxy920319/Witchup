//! Opt-in local stdin endpoint. One item per acknowledgement keeps interruption
//! boundaries explicit. Closing stdin never schedules another removal.
use super::*;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::io::{BufRead, Read, Write};
use std::time::{SystemTime, UNIX_EPOCH};
type R<T> = wumode_core::Result<T>;

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum Request {
    Scan {},
    List {},
    Preview { tokens: Vec<String> },
    Status { plan: String },
    Cancel { plan: String },
    Confirm { plan: String },
    Resume { plan: String, cursor: usize },
}
#[derive(Serialize, Deserialize)]
struct Batch {
    plan: String,
    issued: u64,
    rows: Vec<Value>,
    state: String,
    results: Vec<Value>,
}
fn now() -> R<u64> {
    Ok(SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs())
}
impl Batch {
    fn save(&self, dir: &Path) -> R<()> {
        review::cleanup_checkpoint(dir, Some(&serde_json::to_value(self)?))?;
        Ok(())
    }
    fn status(&self) -> Value {
        json!({"plan":self.plan,"state":self.state,"cursor":self.results.len(),
               "total":self.rows.len(),"results":self.results,"expires":self.issued+CONFIRM_TTL.as_secs()})
    }
}
fn allowed(dir: &Path, row: &Value) -> bool {
    ["path", "repo"].iter().all(|k| {
        row[*k]
            .as_str()
            .and_then(|s| Path::new(s).canonicalize().ok())
            .is_some_and(|p| directory_authorized(dir, &p))
    })
}
fn listing(items: &[Value]) -> Vec<Value> {
    items
        .iter()
        .map(|r| {
            let mut v = confirm_item(r);
            v["selectable"] = json!(selectable(r, false));
            v["reason"] = r["reason"].clone();
            v["protected"] = r["protected"].clone();
            v["held"] = r["held"].clone();
            v["registration"] = r["registration"].clone();
            if selectable(r, false) {
                v["token"] = r["token"].clone();
            }
            v
        })
        .collect()
}
fn request(d: &Desktop, req: Request) -> R<Value> {
    let dir = &d.dir;
    let _guard = d.candidates.try_lock().map_err(|_| "busy")?;
    let live = || d.job.lock().is_ok_and(|j| !j.paused && !j.quitting) && d.local_task.idle();
    if matches!(req, Request::List {} | Request::Scan {}) {
        let mut notes = vec![];
        if matches!(req, Request::Scan {}) {
            if !live() {
                return Err("busy".into());
            }
            let cfg = d.job.lock().unwrap().patrol.config.clone();
            notes = inspect(d, &cfg, false);
            if notes.iter().any(|l| l.starts_with("未完成")) {
                return Err("interrupted".into());
            }
        }
        // Resolve each saved location once for listing. The executor acquires fresh
        // grants for every removal even if a directory was listed previously.
        let mut roots = vec![];
        for choice in saved::list(dir)? {
            let mut path = None;
            if let Ok(pin) = saved::authorize(dir, choice.id, false, |root| {
                path = Path::new(root).canonicalize().ok();
                path.is_some()
            }) {
                if let Some(p) = path {
                    roots.push((p, pin));
                }
            }
        }
        let in_scope = |p: &str| {
            Path::new(p)
                .canonicalize()
                .is_ok_and(|p| roots.iter().any(|(r, _)| p.starts_with(r)))
        };
        let items: Vec<_> = review::panel(dir)?["items"]
            .as_array()
            .ok_or("missing snapshot")?
            .iter()
            .filter(|r| {
                r["repo"].as_str().is_some_and(in_scope)
                    && (r["registration"] == true || r["path"].as_str().is_some_and(in_scope))
            })
            .cloned()
            .collect();
        return Ok(json!({"items":listing(&items),"notes":notes}));
    }
    if let Request::Preview { tokens } = req {
        let rows = selected_rows(&review::panel(dir)?, &tokens, false)?;
        if !rows.iter().all(|r| allowed(dir, r)) {
            return Err("revoked".into());
        }
        let message = selection_message(&rows, false)?;
        let plan = format!(
            "{:x}",
            Sha256::digest(serde_json::to_vec(&json!([
                tokens,
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)?
                    .as_nanos()
                    .to_string()
            ]))?)
        );
        let b = Batch {
            plan,
            issued: now()?,
            rows,
            state: "preview".into(),
            results: vec![],
        };
        b.save(dir)?;
        let mut reply = b.status();
        reply["items"] = json!(listing(&b.rows));
        reply["message"] = json!(message);
        return Ok(reply);
    }
    let id = match &req {
        Request::Status { plan }
        | Request::Cancel { plan }
        | Request::Confirm { plan }
        | Request::Resume { plan, .. } => plan,
        _ => unreachable!(),
    };
    let mut b: Batch =
        serde_json::from_value(review::cleanup_checkpoint(dir, None)?.ok_or("no_plan")?)?;
    if &b.plan != id {
        return Err("superseded".into());
    }
    // An interrupted write may have succeeded. Never retry this item blindly.
    if b.state == "applying" {
        b.results
            .push(json!({"state":"unknown","reason":"核对回收记录后重新预览此项"}));
        b.state = if b.results.len() == b.rows.len() {
            "finished"
        } else {
            "interrupted"
        }
        .into();
        b.save(dir)?;
        return Ok(b.status());
    }
    if matches!(req, Request::Status { .. }) {
        return Ok(b.status());
    }
    if matches!(req, Request::Cancel { .. }) {
        if !matches!(b.state.as_str(), "finished" | "cancelled" | "expired") {
            b.state = "cancelled".into();
            b.save(dir)?;
        }
        return Ok(b.status());
    }
    let index = b.results.len();
    let valid = match req {
        Request::Confirm { .. } => b.state == "preview" && index == 0,
        Request::Resume { cursor, .. } => {
            cursor == index && matches!(b.state.as_str(), "paused" | "interrupted")
        }
        _ => false,
    };
    if !valid {
        let mut status = b.status();
        status["duplicate_or_stale"] = json!(true);
        return Ok(status);
    }
    if !matches!(now()?.checked_sub(b.issued),Some(n) if n < CONFIRM_TTL.as_secs()) {
        b.state = "expired".into();
        b.save(dir)?;
        return Ok(b.status());
    }
    if !live() {
        return Err("busy".into());
    }
    let row = b.rows.get(index).ok_or("no_item")?;
    if !allowed(dir, row) {
        return Err("revoked_or_missing".into());
    }
    let token = row["token"].as_str().ok_or("bad_token")?.to_owned();
    let fresh = selected_rows(&review::panel(dir)?, &[token], false)?;
    if confirm_item(&fresh[0]) != confirm_item(row) {
        return Err("changed".into());
    }
    b.state = "applying".into();
    b.save(dir)?;
    let result = patrol::cleanup_task(true, || run_selection(d, &fresh, false, &|| true))?;
    b.results.push(json!({"removed":result["removed"],"bytes":result["bytes"],
        "reason":result["skips"][0]["reason"].as_str().or_else(||result["failures"][0]["reason"].as_str())}));
    b.state = if index + 1 == b.rows.len() || result["removed"] != 1 {
        "finished"
    } else {
        "paused"
    }
    .into();
    b.save(dir)?;
    Ok(b.status())
}

fn line(d: &Desktop, input: &[u8]) -> Value {
    let result = serde_json::from_slice(input)
        .map_err(|_| "invalid_request".into())
        .and_then(|v| request(d, v));
    result.unwrap_or_else(|e| json!({"error":e.to_string()}))
}
pub(crate) fn serve(d: Arc<Desktop>) -> R<()> {
    let mut input = std::io::stdin().lock();
    let mut out = std::io::stdout().lock();
    loop {
        let mut buf = Vec::new();
        if input.by_ref().take(65537).read_until(b'\n', &mut buf)? == 0 {
            break;
        }
        if buf.len() > 65536 {
            return Err("oversized request".into());
        }
        writeln!(out, "{}", line(&d, &buf))?;
        out.flush()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::windows::fs::OpenOptionsExt};
    fn call(d: &Desktop, q: Value) -> Value {
        line(d, q.to_string().as_bytes())
    }
    #[test]
    fn headless_round_trip() -> R<()> {
        let tmp = tempfile::tempdir()?;
        let state = tmp.path().join("data");
        let repo = tmp.path().join("repo");
        fs::create_dir(&state)?;
        fs::create_dir(&repo)?;
        assert!(
            std::process::Command::new("git")
                .current_dir(&repo)
                .args(["init", "-b", "main"])
                .output()?
                .status
                .success()
        );
        for n in ["one", "two", "hold", "other"] {
            let dir = repo.join(n).join(".pytest_cache");
            fs::create_dir_all(&dir)?;
            let file = dir.join("CACHEDIR.TAG");
            fs::write(&file, b"test")?;
            for p in [&file, &dir] {
                fs::File::options()
                    .access_mode(0x100)
                    .custom_flags(0x02000000)
                    .open(p)?
                    .set_modified(SystemTime::now() - Duration::from_secs(172800))?;
            }
        }
        let grant = saved::remember(&state, &repo)?;
        review::workspace::scan(&state, &[repo.clone()], false, || true)?;
        review::protect(&state, &[label(&repo.join("hold"))])?;
        let d = Desktop::local(state.clone());
        let items = call(&d, json!({"action":"list"}));
        let rows = items["items"].as_array().unwrap();
        assert_eq!(
            rows.iter().filter(|v| v["selectable"] == true).count(),
            3,
            "{items}"
        );
        let tokens: Vec<_> = rows
            .iter()
            .filter(|v| v["selectable"] == true && !v["path"].as_str().unwrap().contains("other"))
            .map(|v| v["token"].clone())
            .collect();
        let preview = || call(&d, json!({"action":"preview","tokens":tokens}))["plan"].clone();
        let confirm = |id: &Value| call(&d, json!({"action":"confirm","plan":id}));
        let plan = preview();
        assert!(plan.is_string());
        assert_eq!(
            call(&d, json!({"action":"cancel","plan":plan}))["state"],
            "cancelled"
        );
        assert_eq!(confirm(&plan)["duplicate_or_stale"], true);
        let expired = preview();
        let mut b: Batch =
            serde_json::from_value(review::cleanup_checkpoint(&state, None)?.unwrap())?;
        b.issued = 0;
        b.save(&state)?;
        assert_eq!(confirm(&expired)["state"], "expired");
        let id = preview();
        assert_eq!(confirm(&expired)["error"], "superseded");
        let first = confirm(&id);
        assert_eq!(first["state"], "paused", "{first}");
        assert_eq!(confirm(&id)["duplicate_or_stale"], true);
        drop(d);
        let d = Desktop::local(state.clone());
        assert_eq!(call(&d, json!({"action":"status","plan":id}))["cursor"], 1);
        let resume = json!({"action":"resume","plan":id,"cursor":1});
        let result = call(&d, resume.clone());
        assert_eq!(result["results"][1]["removed"], 1, "{result}");
        assert_eq!(call(&d, resume)["duplicate_or_stale"], true);
        for n in ["one", "two"] {
            assert!(!repo.join(n).join(".pytest_cache").exists())
        }
        let other = rows
            .iter()
            .find(|r| r["path"].as_str().unwrap().contains("other"))
            .unwrap();
        let id = call(&d, json!({"action":"preview","tokens":[other["token"]]}))["plan"].clone();
        saved::forget(&state, grant)?;
        assert_eq!(
            call(&d, json!({"action":"confirm","plan":id}))["error"],
            "revoked_or_missing"
        );
        assert_eq!(call(&d, json!({"action":"list"}))["items"], json!([]));
        for n in ["hold", "other"] {
            assert!(repo.join(n).join(".pytest_cache/CACHEDIR.TAG").exists())
        }
        let mut b: Batch =
            serde_json::from_value(review::cleanup_checkpoint(&state, None)?.unwrap())?;
        b.state = "applying".into();
        b.save(&state)?;
        assert_eq!(
            call(&d, json!({"action":"confirm","plan":id}))["results"][0]["state"],
            "unknown"
        );
        Ok(())
    }
    #[test]
    fn integrated_portfolio() {
        let mut rows = vec![];
        for i in 0..316 {
            let mut r = json!({"token":format!("item{i}"),"path":format!("D:/sample/{i}"),"eligible":i<217,"registration":i>=224,"pending":(217..224).contains(&i),"facts":{"bytes":4096}});
            if (217..224).contains(&i) {
                r["reason"] = json!("尚未合入")
            }
            rows.push(r)
        }
        let list = listing(&rows);
        let panel = json!({"items":rows});
        let tokens: Vec<_> = list
            .iter()
            .filter_map(|v| v["token"].as_str().map(String::from))
            .collect();
        assert_eq!(selected_rows(&panel, &tokens, false).unwrap().len(), 217);
        assert_eq!(list.iter().filter(|v| v["reason"] == "尚未合入").count(), 7);
        assert_eq!(
            list.iter()
                .filter(|r| r["selectable"] == false && r["registration"] == true)
                .count(),
            92
        );
        for i in 217..316 {
            assert!(selected_rows(&panel, &[format!("item{i}")], false).is_err())
        }
    }
}
