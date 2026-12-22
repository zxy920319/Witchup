//! Only published scope metadata and explicitly supplied JSON. Never start tools.
use crate::{Result, coordinator::local_data, store};
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};
#[derive(Serialize)]
pub struct Item {
    kind: &'static str,
    name: String,
    origin: String,
    state: &'static str,
    flags: BTreeSet<&'static str>,
}
#[derive(Serialize)]
pub struct Environment {
    items: Vec<Item>,
    added: Vec<String>,
    removed: Vec<String>,
    changed: Vec<String>,
    pub baseline: bool,
    pub run: i64,
}
fn label(text: &str) -> String {
    let value = text.to_ascii_lowercase();
    if value.is_empty()
        || value.len() > 60
        || [
            "sk-",
            "hf_",
            "github_pat_",
            "ghp_",
            "token",
            "secret",
            "password",
            "api_key",
            "apikey",
            "bearer",
        ]
        .iter()
        .any(|key| value.contains(key))
        || !value
            .chars()
            .all(|c| c.is_alphanumeric() || "_.-".contains(c))
    {
        "名称已隐藏".to_owned()
    } else {
        text.to_owned()
    }
}
fn inspect(data: &Value, flags: &mut BTreeSet<&'static str>, depth: usize) -> Result<()> {
    if depth > 16 {
        return Err("too deep".into());
    }
    match data {
        Value::Object(map) => {
            for (key, val) in map {
                let k = key.to_ascii_lowercase().replace(['-', '_'], "");
                if [
                    "token",
                    "apikey",
                    "secret",
                    "password",
                    "authorization",
                    "bearer",
                ]
                .iter()
                .any(|t| k.contains(t))
                    && !k.contains("env")
                    && !k.ends_with("var")
                    && val
                        .as_str()
                        .is_some_and(|s| !s.is_empty() && !s.starts_with(['$', '{', '%']))
                {
                    flags.insert("疑似明文凭据");
                }
                if (matches!(
                    k.as_str(),
                    "dangerouslyskippermissions" | "autoapprove" | "allowall" | "yolo"
                ) && val == true)
                    || (k == "approvalpolicy" && val == "never")
                    || (k == "sandboxmode" && val == "danger-full-access")
                {
                    flags.insert("权限范围过宽");
                }
                inspect(val, flags, depth + 1)?;
            }
        }
        Value::Array(values) => {
            for val in values {
                inspect(val, flags, depth + 1)?
            }
        }
        Value::String(s) => {
            let folded = s.to_ascii_lowercase();
            if folded.contains("@latest") {
                flags.insert("浮动版本");
            }
            if ["/", "~", "%userprofile%"].contains(&folded.as_str())
                || (folded.as_bytes().get(1) == Some(&b':')
                    && folded[2..].trim_matches(['\\', '/']).is_empty())
            {
                flags.insert("核对宽泛路径");
            }
            if [
                "--token",
                "--api-key",
                "--password",
                "key=",
                "token=",
                "bearer ",
                "sk-",
                "hf_",
            ]
            .iter()
            .any(|needle| folded.contains(needle))
                || (folded.contains("://") && folded.contains('@'))
            {
                flags.insert("核对凭据参数");
            }
            if folded.contains("--dangerously") || folded.contains("--yolo") {
                flags.insert("权限范围过宽");
            }
        }
        _ => {}
    }
    Ok(())
}
fn config(raw: &str) -> Result<Vec<Item>> {
    if raw.trim().is_empty() {
        return Ok(vec![]);
    }
    if raw.len() > 262144 {
        return Err("too large".into());
    }
    crate::unique::check(raw.as_bytes()).map_err(|_| "ambiguous")?;
    let data: Value = serde_json::from_str(raw)?;
    let root = data.as_object().ok_or("object required")?;
    let mut flags = BTreeSet::new();
    inspect(&data, &mut flags, 0)?;
    let mut items = vec![Item {
        kind: "agent",
        name: "手动配置".into(),
        origin: "仅本次".into(),
        state: "运行状态未知",
        flags,
    }];
    // Only collapse identical aliases within this supplied object. Never use
    // display labels to identify configurations, since several names may be redacted.
    let mut aliases: BTreeMap<&str, Vec<&Value>> = BTreeMap::new();
    for key in ["mcp_servers", "mcpServers", "mcp", "plugins", "skills"] {
        let Some(section) = root.get(key) else {
            continue;
        };
        for (name, row) in section.as_object().ok_or("invalid section")? {
            if items.len() > 512 {
                return Err("too many entries".into());
            }
            let kind = match key {
                "plugins" => "plugin",
                "skills" => "skill",
                _ => "mcp",
            };
            if kind == "mcp" {
                let declarations = aliases.entry(name).or_default();
                if declarations.contains(&row) {
                    continue;
                }
                declarations.push(row);
            }
            let mut flags = BTreeSet::new();
            inspect(row, &mut flags, 0)?;
            let active = row["enabled"].as_bool().or_else(|| row.as_bool());
            let blocked = row["disabled"].as_bool();
            let state = if kind == "mcp"
                && data["disabledMcpServers"]
                    .as_array()
                    .is_some_and(|v| v.iter().any(|s| s.as_str() == Some(name)))
            {
                "禁用"
            } else if active.is_some() && active == blocked {
                flags.insert("开关冲突");
                "开关冲突"
            } else {
                match active.or_else(|| blocked.map(|v| !v)) {
                    Some(true) => "启用",
                    Some(false) => "禁用",
                    None => "未声明",
                }
            };
            let origin = if row.get("command").is_some() {
                "命令配置"
            } else if row.get("url").is_some() || row.get("httpUrl").is_some() {
                "远程配置"
            } else {
                "手动配置"
            };
            items.push(Item {
                kind,
                name: label(name),
                state,
                origin: origin.into(),
                flags,
            })
        }
    }
    Ok(items)
}
type Skills = BTreeMap<String, Option<String>>;
fn project(dir: &Path, run: i64) -> Result<([u8; 32], Skills)> {
    let scope:Vec<u8>=store::control(dir)?.query_row("SELECT b.scope FROM baselines b JOIN scans s ON b.id=s.id JOIN scan_policy p ON p.id=s.id WHERE b.id=? AND s.status='complete' AND p.policy IN (3,4) AND s.offline=0 AND s.errors=0",[run],|r|r.get(0))?;
    let key = Sha256::new()
        .chain_update(b"scope.environment.1")
        .chain_update(scope)
        .finalize()
        .into();
    let skills = store::published(dir, run, |tx| {
        let mut query=tx.prepare("SELECT path,hex(digest) FROM entries WHERE run=? AND lower(path) LIKE '%skill.md' ORDER BY path LIMIT 513")?;
        let mut result = Skills::new();
        for row in query.query_map([run], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })? {
            let (name, hash) = row?;
            let parts = name.split('\\').collect::<Vec<_>>();
            if !parts
                .last()
                .is_some_and(|n| n.eq_ignore_ascii_case("skill.md"))
                || parts.len() < 2
            {
                continue;
            }
            if name.len() > 512 || result.len() >= 512 {
                return Err("limit".into());
            }
            result.insert(name, (!hash.is_empty()).then_some(hash));
        }
        Ok(result)
    })?;
    Ok((key, skills))
}
fn database(dir: &Path) -> Result<rusqlite::Connection> {
    let c = store::control(dir)?;
    c.execute_batch(
        "CREATE TABLE IF NOT EXISTS skill_baselines(scope BLOB PRIMARY KEY,sealed BLOB NOT NULL)",
    )?;
    Ok(c)
}
pub fn save(dir: &Path, run: i64, confirm: impl FnOnce(usize) -> bool) -> Result<bool> {
    let (key, skills) = project(dir, run)?;
    if !confirm(skills.len()) {
        return Ok(false);
    }
    let bytes = serde_json::to_vec(&skills)?;
    if bytes.len() > 120000 || project(dir, run)? != (key, skills) {
        return Err("changed".into());
    }
    database(dir)?.execute(
        "INSERT OR REPLACE INTO skill_baselines VALUES(?,?)",
        rusqlite::params![key, local_data(key, &bytes, true)?],
    )?;
    Ok(true)
}
fn display(path: &str) -> String {
    path.split('\\').map(label).collect::<Vec<_>>().join("\\")
}
pub fn review(dir: &Path, run: i64, raw: &str) -> Result<Environment> {
    use rusqlite::OptionalExtension;
    let mut items = config(raw)?;
    let (key, skills) = project(dir, run)?;
    let bytes = database(dir)?
        .query_row(
            "SELECT sealed FROM skill_baselines WHERE scope=?",
            [key],
            |r| r.get::<_, Vec<u8>>(0),
        )
        .optional()?;
    let baseline = bytes.is_some();
    let previous: Skills = match bytes {
        Some(data) => serde_json::from_slice(&local_data(key, &data, false)?)?,
        None => Skills::new(),
    };
    let mut added = Vec::new();
    let mut changed = Vec::new();
    for (path, digest) in &skills {
        let mut flags = BTreeSet::new();
        if baseline {
            match previous.get(path) {
                None => added.push(display(path)),
                Some(old) if old.is_some() && digest.is_some() && old != digest => {
                    changed.push(display(path))
                }
                Some(old) if old.is_none() || digest.is_none() => {
                    flags.insert("未核对内容");
                }
                _ => {}
            }
        }
        if digest.is_some() && skills.iter().any(|(p, d)| p != path && d == digest) {
            flags.insert("内容相同");
        }
        items.push(Item {
            kind: "skill",
            name: label(path.rsplit('\\').nth(1).ok_or("missing name")?),
            origin: display(path),
            state: "已发现",
            flags,
        });
    }
    let removed = previous
        .keys()
        .filter(|key| !skills.contains_key(*key))
        .map(|k| display(k))
        .collect();
    let mut seen = BTreeMap::new();
    for item in &items {
        *seen
            .entry((item.kind, item.name.to_lowercase()))
            .or_insert(0) += 1;
    }
    for item in &mut items {
        if item.name != "名称已隐藏" && seen[&(item.kind, item.name.to_lowercase())] > 1 {
            item.flags.insert("同名多处配置");
        }
    }
    Ok(Environment {
        items,
        added,
        removed,
        changed,
        baseline,
        run,
    })
}
#[cfg(test)]
mod tests;
