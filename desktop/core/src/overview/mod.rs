//! Workspace activity: only opaque read markers survive a view. No titles,
//! repository paths, prompts, device or account names are stored here.
use rusqlite::Connection;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::path::Path;
pub mod pulls;
pub mod sessions;
pub mod trees;
pub mod decisions;

fn markers(dir: &Path) -> crate::Result<Connection> {
    let c = crate::store::control(dir)?;
    c.execute_batch(
        "CREATE TABLE IF NOT EXISTS workspace_seen(
        token TEXT PRIMARY KEY, mask INTEGER NOT NULL, viewed INTEGER NOT NULL)",
    )?;
    Ok(c)
}

// Four independent views: all, project, device, and project + device.
// Project/device values are already part of each event's fingerprint. Keeping
// per-event markers rather than cursors also handles late and tied timestamps.
pub fn annotate(dir: &Path, source: &str, data: &mut Value) -> crate::Result<()> {
    let c = markers(dir)?;
    let mut stmt =
        c.prepare("SELECT coalesce((SELECT mask FROM workspace_seen WHERE token=?1),0)")?;
    let scope = data["scope"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("missing scope")?
        .to_owned();
    for row in data["events"].as_array_mut().ok_or("missing events")? {
        let id = row["id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or("missing event id")?;
        let key = serde_json::to_vec(&(
            source,
            &scope,
            &row["project"],
            &row["device"],
            id,
            &row["time"],
        ))?;
        let token = format!("{:x}", Sha256::digest(key));
        let mask: u8 = stmt.query_row([&token], |r| r.get(0))?;
        row["seen"] = mask.into();
        row["token"] = Value::String(token);
    }
    Ok(())
}

pub fn viewed(dir: &Path, mask: u8, tokens: &[String]) -> crate::Result<()> {
    if !matches!(mask, 1 | 2 | 4 | 8)
        || tokens.is_empty()
        || tokens.len() > 64
        || tokens
            .iter()
            .any(|t| t.len() != 64 || !t.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return Err("invalid marker".into());
    }
    let mut c = markers(dir)?;
    let tx = c.transaction()?;
    {
        let mut stmt = tx.prepare(
            "INSERT INTO workspace_seen VALUES(?1,?2,unixepoch())
         ON CONFLICT(token) DO UPDATE SET mask=mask|?2, viewed=unixepoch()",
        )?;
        for t in tokens {
            stmt.execute(rusqlite::params![t, mask])?;
        }
    }
    tx.execute(
        "DELETE FROM workspace_seen WHERE viewed < unixepoch('-62 days')",
        [],
    )?;
    tx.commit()?;
    Ok(())
}

pub fn github_pr(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://github.com/") else {
        return false;
    };
    let parts: Vec<_> = rest.split('/').collect();
    let [owner, repo, "pull", number] = parts.as_slice() else {
        return false;
    };
    [owner, repo].iter().all(|s| {
        !s.is_empty()
            && s.len() <= 100
            && !matches!(**s, "." | "..")
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
    }) && number.bytes().all(|b| b.is_ascii_digit())
        && number.parse::<u64>().is_ok_and(|n| n > 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn seen_scope_replay_and_late_arrival() -> crate::Result<()> {
        let d = tempfile::tempdir()?;
        let original = json!({"scope":"a","events":[
            {"id":"a","project":"p","device":"d","time":99},
            {"id":"b","project":"p","device":"d","time":99}
        ]});
        let read = |mut v: Value, src: &str| -> crate::Result<Value> {
            annotate(d.path(), src, &mut v)?;
            Ok(v)
        };
        let first = read(original.clone(), "sessions")?;
        let token = first["events"][0]["token"].as_str().unwrap().to_string();
        assert!(viewed(d.path(), 3, &[token.clone()]).is_err());
        assert!(viewed(d.path(), 1, &[token.clone(), "bad".into()]).is_err());
        for mask in [1, 1, 8] {
            viewed(d.path(), mask, std::slice::from_ref(&token))?;
        }
        let mut next = original.clone();
        next["events"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id":"late","time":90}));
        let v = read(next, "sessions")?;
        assert_eq!(v["events"][0]["seen"], 9);
        assert_eq!(v["events"][1]["seen"], 0);
        assert_eq!(v["events"][2]["seen"], 0);
        assert_eq!(read(original.clone(), "trees")?["events"][0]["seen"], 0);
        for field in ["project", "device", "scope"] {
            let mut other = original.clone();
            if field == "scope" {
                other[field] = "other".into()
            } else {
                other["events"][0][field] = "other".into()
            }
            assert_eq!(read(other, "sessions")?["events"][0]["seen"], 0);
        }
        Ok(())
    }
    #[test]
    fn only_direct_pull_links() {
        assert!(github_pr("https://github.com/a/b.c/pull/42"));
        for bad in [
            "http://github.com/a/b/pull/1",
            "https://github.com.evil/a/b/pull/1",
            "https://github.com/a/../pull/1",
            "https://github.com/a/b/pull/1?x",
            "file:///tmp/x",
        ] {
            assert!(!github_pr(bad))
        }
    }
}
