//! Browser access is independent of the development binding and the agent client.
use super::*;
use crate::overview::{pulls, trees};
use rusqlite::OptionalExtension;
use std::path::PathBuf;

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Query {
    pub project: Option<String>,
    pub device: Option<String>,
    pub locate: bool,
    pub choice: Option<String>,
    pub task: Option<String>,
    pub check: Option<super::readiness::Check>,
}

#[derive(Deserialize, Serialize)]
struct Summary {
    schema_version: u8,
    project_id: String,
    name: String,
    repository: Option<Repository>,
    instruction_revision: u64,
    policy: Option<Policy>,
}
#[derive(Deserialize, Serialize)]
struct Policy {
    revision: u64,
    ticket: String,
    delivery: String,
}
#[derive(Deserialize, Serialize)]
struct Repository {
    provider: String,
    id: u64,
    full_name: String,
    target: String,
    binding_revision: u64,
}

fn safe_summary(v: Value, p: &str) -> Result<Summary> {
    let s: Summary = serde_json::from_value(v)?;
    if s.schema_version != 1 || s.project_id != p || s.name.trim().is_empty() || s.name.len() > 512
    {
        return Err("unsupported".into());
    }
    if let Some(r) = &s.repository {
        if r.provider != "github"
            || r.id == 0
            || r.binding_revision == 0
            || crate::review::PullRequest::parse(&format!(
                "https://github.com/{}/pull/1",
                r.full_name
            ))
            .is_err()
        {
            return Err("unsupported".into());
        }
    }
    Ok(s)
}
fn error(e: Box<dyn std::error::Error + Send + Sync>) -> Value {
    let code = if connection_failure(&e) == "unconfirmed" {
        "denied"
    } else if e
        .downcast_ref::<std::io::Error>()
        .is_some_and(|v| v.kind() == std::io::ErrorKind::Unsupported)
    {
        "unsupported"
    } else {
        "offline"
    };
    json!({"state":code})
}
fn key(link: &Link, p: &str, r: &Repository) -> String {
    format!(
        "{:x}",
        Sha256::digest(format!(
            "{}|{}|{}|{}|{}",
            link.origin, link.device, p, r.id, r.binding_revision
        ))
    )
}
fn remembered(dir: &Path, k: &str) -> Result<Option<PathBuf>> {
    let c = db(dir)?;
    if !c.table_exists(None, "project_folders")? {
        return Ok(None);
    }
    let raw: Option<Vec<u8>> = c
        .query_row("SELECT body FROM project_folders WHERE k=?", [k], |r| {
            r.get(0)
        })
        .optional()?;
    raw.map(|b| {
        Ok(serde_json::from_slice(&local_data(
            Sha256::digest(k).into(),
            &b,
            false,
        )?)?)
    })
    .transpose()
}
fn remember(dir: &Path, k: &str, path: &Path) -> Result<()> {
    let c = db(dir)?;
    c.execute_batch(
        "CREATE TABLE IF NOT EXISTS project_folders(k TEXT PRIMARY KEY,body BLOB NOT NULL)",
    )?;
    let body = local_data(Sha256::digest(k).into(), &serde_json::to_vec(path)?, true)?;
    c.execute(
        "INSERT OR REPLACE INTO project_folders VALUES(?,?)",
        rusqlite::params![k, body],
    )?;
    Ok(())
}
fn same_link(dir: &Path, l: &Link) -> bool {
    load(dir)
        .ok()
        .flatten()
        .is_some_and(|v| v.device == l.device && v.origin == l.origin && v.token == l.token)
}
fn list(v: &Value, name: &str) -> Vec<Value> {
    v["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|row| {
            row["github"]
                .as_str()
                .is_some_and(|s| s.eq_ignore_ascii_case(name))
                && row["path"].is_string()
                && row["id"].is_string()
        })
        .map(|r| json!({"path":r["path"],"id":r["id"],"branch":r["branch"]}))
        .collect()
}

fn valid_key(key: &str) -> bool {
    key.len() <= 64
        && key.split_once('-').is_some_and(|(prefix, n)| {
            !prefix.is_empty()
                && prefix
                    .bytes()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
                && !n.is_empty()
                && n.bytes().all(|b| b.is_ascii_digit())
        })
}

fn inspect(
    dir: &Path,
    l: &Link,
    p: &str,
    out: &mut Value,
    check: &super::readiness::Check,
    task: Option<&str>,
) -> Result<()> {
    out["readiness"] = super::readiness::inspect(dir, l, p, out, check)?;
    let Some(key) = task else { return Ok(()) };
    let url = format!("{}/app/#board?project={p}&ticket={key}", l.origin);
    if !valid_key(key) || target(&url)? != (l.origin.clone(), p.to_owned()) {
        return Err("target".into());
    }
    let mut result = match check.operation.as_str() {
        "manual" if out["state"] == "ready" => json!({"state":"checked"}),
        "manual" => json!({"state":"copy"}),
        "development" if out["state"] == "ready" && out["readiness"]["state"] == "ready" => {
            let Some(b) = l.development.as_ref().filter(|b| b.project == p) else {
                return Err("binding".into());
            };
            b.inspect_ticket(dir, &l.origin, &l.device, key, &check.tool)
                .unwrap_or_else(|_| json!({"state":"unverified"}))
        }
        "development" => json!({"state":"blocked"}),
        _ => return Err("operation".into()),
    };
    result["url"] = json!(url);
    result["key"] = json!(key);
    out["task"] = result;
    if !same_link(dir, l) {
        *out = json!({"state":"changed"});
    }
    Ok(())
}

#[test]
fn original_ticket_only() {
    assert!(valid_key("WI-031"));
    for key in [
        "",
        "WI-",
        "WI-1&ticket=WI-2",
        "WI-2#",
        "A-3/",
        "A-1\n",
        "-3",
    ] {
        assert!(!valid_key(key))
    }
}

pub fn read(dir: &Path, q: Query, pin: Option<[u8; 32]>, picked: Option<PathBuf>) -> Result<Value> {
    let check = q.check.clone();
    if q.task.is_some() && (check.is_none() || q.device.is_none()) {
        return Err("explicit target required".into());
    }
    if check.is_some()
        && (q.choice.is_some() || picked.is_some() || q.locate || q.project.is_none())
    {
        return Err("diagnosis is read only".into());
    }
    let Some(l) = load(dir)? else {
        return Ok(json!({"state":"unpaired"}));
    };
    if q.device.as_ref().is_some_and(|v| *v != l.device) {
        return Ok(json!({"state":"changed"}));
    }
    let instance = id()?;
    let projects: Vec<String> = match l.call(&instance, &l.root, "projects", json!({})) {
        Ok(v) => serde_json::from_value(v)?,
        Err(e) => return Ok(error(e)),
    };
    let projects: Vec<_> = projects
        .into_iter()
        .filter(|p| target(&format!("https://local.invalid/?project={p}")).is_ok() && p.len() == 36)
        .collect();
    if !same_link(dir, &l) {
        return Ok(json!({"state":"changed"}));
    }
    let mut out = json!({"state":"listed","origin":l.origin,"device":l.device,"projects":projects});
    let Some(p) = q.project.as_deref() else {
        return Ok(out);
    };
    if !projects.iter().any(|id| id == p) {
        return Ok(json!({"state":"denied"}));
    }
    let fetch = || l.call(&instance, p, "project-summary", json!({}));
    let s = match fetch() {
        Err(e) => {
            if !same_link(dir, &l) {
                return Ok(json!({"state":"changed"}));
            }
            out["state"] = error(e)["state"].clone();
            if out["state"] == "unsupported"
                && let Some(check) = &check
            {
                inspect(dir, &l, p, &mut out, check, q.task.as_deref())?;
            }
            return Ok(out);
        }
        Ok(v) => match safe_summary(v, p) {
            Ok(s) => s,
            Err(_) => return Ok(json!({"state":"unsupported"})),
        },
    };
    if !same_link(dir, &l) {
        return Ok(json!({"state":"changed"}));
    }
    out["summary"] = json!(s);
    out["state"] = json!("ready");
    out["board"] = json!(format!("{}/app/#board?project={p}", l.origin));
    let Some(repo) = &s.repository else {
        out["match"] = json!("no_repository");
        if let Some(check) = &check {
            inspect(dir, &l, p, &mut out, check, q.task.as_deref())?;
            if !same_link(dir, &l) {
                return Ok(json!({"state":"changed"}));
            }
        }
        return Ok(out);
    };
    let k = key(&l, p, repo);
    let existing = remembered(dir, &k)?;
    let explicit = picked.is_some() || q.choice.is_some();
    let mut candidate = picked.or(existing);
    out["match"] = json!("unchecked");
    if q.locate || q.choice.is_some() {
        let view = trees::query(dir)?;
        let rows = list(&view, &repo.full_name);
        out["partial"] = view["partial"].clone();
        if let Some(choice) = q.choice {
            let Some(row) = rows.iter().find(|r| r["id"] == choice) else {
                return Ok(json!({"state":"changed"}));
            };
            candidate = row["path"].as_str().map(PathBuf::from);
        }
        out["match"] = json!(match rows.len() {
            0 => "missing",
            1 => "candidate",
            _ => "ambiguous",
        });
        out["candidates"] = json!(rows);
    }
    if let Some(path) = candidate {
        let local = || {
            crate::worktrees::project_origin(&path)
                .is_some_and(|n| n.eq_ignore_ascii_case(&repo.full_name))
        };
        let verified =
            local() && pulls::repository_id(&repo.full_name, pin) == Some(repo.id) && local();
        out["match"] = json!(if verified { "verified" } else { "unverified" });
        if verified {
            out["directory"] = json!(path)
        }
    }
    if let Some(check) = &check {
        inspect(dir, &l, p, &mut out, check, q.task.as_deref())?;
    }
    if check.is_some()
        || q.locate
        || explicit
        || out["match"] == "verified"
        || out["match"] == "unverified"
    {
        let latest = match fetch() {
            Ok(v) => v,
            Err(e) => return Ok(error(e)),
        };
        if !same_link(dir, &l)
            || safe_summary(latest, p)
                .ok()
                .is_none_or(|v| json!(v) != out["summary"])
        {
            return Ok(json!({"state":"changed"}));
        }
        if explicit && let Some(path) = out["directory"].as_str() {
            remember(dir, &k, Path::new(path))?
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn projection_scopes_and_forks() -> Result<()> {
        let mut v = json!({"schema_version":1,"project_id":"p","name":"Demo","repository":null,"policy":null,"instruction_revision":7,"private":"secret"});
        let s = safe_summary(v.clone(), "p")?;
        assert!(s.repository.is_none() && !json!(s).to_string().contains("secret"));
        assert!(safe_summary(v.clone(), "another").is_err());
        v["repository"] = json!({"provider":"github","id":9,"full_name":"a/demo","target":"main","binding_revision":2});
        let r = safe_summary(v, "p")?.repository.unwrap();
        let mut link = Link {
            origin: "https://h.test".into(),
            device: id()?,
            root: id()?,
            token: "hidden".into(),
            development: None,
        };
        let tmp = tempfile::tempdir()?;
        let k = key(&link, "p", &r);
        remember(tmp.path(), &k, tmp.path())?;
        assert_eq!(remembered(tmp.path(), &k)?.unwrap(), tmp.path());
        assert_ne!(k, key(&link, "b", &r));
        link.device = id()?;
        assert_ne!(k, key(&link, "p", &r));
        let view = json!({"items":[{"github":"A/Demo","path":"one","id":"a"},{"github":"a/demo","path":"two","id":"b"},{"github":"fork/demo","path":"fork","id":"c"}]});
        assert_eq!(list(&view, "a/demo").len(), 2);
        Ok(())
    }
    #[test]
    #[ignore = "explicit read-only paired device"]
    fn paired_summary() -> Result<()> {
        let dir = PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap())
            .join("app.wumode.desktop.preview");
        let p = std::env::var("DECK_TEST_PROJECT")?;
        let out = read(
            &dir,
            Query {
                project: Some(p.clone()),
                ..Default::default()
            },
            None,
            None,
        )?;
        eprintln!(
            "state {} count {} selected {} summary {}",
            out["state"],
            out["projects"].as_array().map_or(0, Vec::len),
            out["projects"]
                .as_array()
                .is_some_and(|a| a.iter().any(|v| *v == p)),
            out["summary"].is_object()
        );
        assert!(matches!(
            out["state"].as_str(),
            Some("ready" | "denied" | "unsupported")
        ));
        Ok(())
    }
}

#[test]
fn root_identity_uses_origin_not_folder_name() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let run = |args: &[&str]| {
        assert!(
            std::process::Command::new("git")
                .current_dir(dir.path())
                .args(args)
                .output()
                .unwrap()
                .status
                .success()
        )
    };
    run(&["init", "-b", "main"]);
    for url in [
        "https://github.com/team/demo",
        "git@github.com:team/demo.git",
        "ssh://git@github.com/team/demo.git",
    ] {
        run(&["config", "remote.origin.url", url]);
        assert_eq!(
            crate::worktrees::project_origin(dir.path()).as_deref(),
            Some("team/demo")
        );
    }
    run(&[
        "config",
        "--add",
        "remote.origin.url",
        "https://github.com/fork/demo.git",
    ]);
    assert!(crate::worktrees::project_origin(dir.path()).is_none());
    Ok(())
}
