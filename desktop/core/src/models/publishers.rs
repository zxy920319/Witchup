//! Offline policy and response validation. No filesystem or network authority.
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

const PUBLISHERS: [&str; 5] = [
    "Wan-AI",
    "black-forest-labs",
    "Qwen",
    "stabilityai",
    "Lightricks",
];

#[derive(Default)]
pub struct Cache {
    stamp: Option<u64>,
    entries: BTreeMap<&'static str, Vec<Entry>>,
}
#[derive(Deserialize, Debug, serde::Serialize)]
pub struct Entry {
    pub id: String,
    #[serde(default)]
    pub pipeline_tag: String,
    #[serde(default, rename = "createdAt")]
    pub created_at: String,
}
fn parse(org: &str, bytes: &[u8]) -> Option<Vec<Entry>> {
    if bytes.len() > 4 * 1024 * 1024 {
        return None;
    }
    crate::unique::check(bytes).ok()?;
    let rows: Vec<Entry> = serde_json::from_slice(bytes).ok()?;
    if rows.len() > 80 {
        return None;
    }
    let mut ids = BTreeSet::new();
    let mut accepted = Vec::new();
    for mut row in rows {
        let Some((owner, name)) = row.id.split_once('/') else {
            continue;
        };
        if !owner.eq_ignore_ascii_case(org)
            || matches!(name, "" | "." | "..")
            || name.len() > 140
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
            || !ids.insert(row.id.to_ascii_lowercase())
        {
            continue;
        }
        row.pipeline_tag = row.pipeline_tag.chars().take(60).collect();
        row.created_at = row.created_at.chars().take(10).collect();
        accepted.push(row)
    }
    (!accepted.is_empty()).then_some(accepted)
}
impl Cache {
    pub fn entries(&self, org: &str) -> &[Entry] {
        self.entries.get(org).map_or(&[], Vec::as_slice)
    }
    /// Caller supplies a separately authorized transport or fixtures. Only
    /// fixed public identifiers reach it, never local names or model data.
    pub fn refresh(
        &mut self,
        online: bool,
        now: u64,
        mut fetch: impl FnMut(&str) -> Option<Vec<u8>>,
    ) -> Vec<&'static str> {
        if !online || self.stamp.is_some_and(|t| now.saturating_sub(t) < 86400) {
            return vec![];
        }
        let mut errors = vec![];
        for org in PUBLISHERS {
            let url = format!(
                "https://huggingface.co/api/models?author={org}&sort=createdAt&direction=-1&limit=80"
            );
            match fetch(&url).and_then(|b| parse(org, &b)) {
                Some(rows) => {
                    self.entries.insert(org, rows);
                    self.stamp = Some(now);
                }
                None => errors.push(org),
            }
        }
        errors
    }
}

#[derive(serde::Serialize)]
pub struct Source {
    pub publisher: &'static str,
    pub at: Option<u64>,
    pub entries: Vec<Entry>,
    pub unavailable: bool,
}
fn load_or_update(
    dir: &std::path::Path,
    now: u64,
    online: bool,
    mut fetch: impl FnMut(&str) -> Option<Vec<u8>>,
    live: &dyn Fn() -> bool,
) -> crate::Result<Vec<Source>> {
    use rusqlite::{OptionalExtension, params};
    let mut db = crate::store::control(dir)?;
    db.execute_batch("CREATE TABLE IF NOT EXISTS public_model_lists(publisher TEXT PRIMARY KEY,stamp INTEGER NOT NULL,items BLOB NOT NULL)")?;
    db.execute_batch("CREATE TABLE IF NOT EXISTS public_model_failures(publisher TEXT PRIMARY KEY,stamp INTEGER NOT NULL)")?;
    let mut cache = Cache::default();
    let mut stamps = BTreeMap::new();
    for org in PUBLISHERS {
        let row:Option<(u64,Vec<u8>)>=db.query_row("SELECT stamp,items FROM public_model_lists WHERE publisher=? AND length(items)<=4194304",[org],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
        if let Some((at, data)) = row
            && let Some(entries) = parse(org, &data)
        {
            cache.stamp = Some(cache.stamp.unwrap_or(0).max(at));
            stamps.insert(org, at);
            cache.entries.insert(org, entries);
        }
    }
    let mut attempted = false;
    let errors = cache.refresh(online, now, |url| {
        attempted = true;
        if !live() {
            return None;
        }
        fetch(url)
    });
    if !live() {
        return Err("revoked".into());
    }
    let tx = db.transaction()?;
    let mut result = Vec::new();
    for org in PUBLISHERS {
        let entries = cache.entries.remove(org).unwrap_or_default();
        if errors.contains(&org) {
            tx.execute("INSERT INTO public_model_failures VALUES(?,?) ON CONFLICT(publisher) DO UPDATE SET stamp=excluded.stamp WHERE excluded.stamp>=stamp", params![org,now])?;
        } else if attempted {
            tx.execute(
                "DELETE FROM public_model_failures WHERE publisher=? AND stamp<=?",
                params![org, now],
            )?;
            let bytes = serde_json::to_vec(&entries)?;
            tx.execute("INSERT INTO public_model_lists VALUES(?,?,?) ON CONFLICT(publisher) DO UPDATE SET stamp=excluded.stamp,items=excluded.items WHERE excluded.stamp>stamp",params![org,now,bytes])?;
            stamps.insert(org, now);
        }
        let unavailable = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM public_model_failures WHERE publisher=? AND stamp>=?)",
            params![org, stamps.get(org).copied().unwrap_or_default()],
            |r| r.get(0),
        )?;
        result.push(Source {
            publisher: org,
            at: stamps.get(org).copied(),
            entries,
            unavailable,
        })
    }
    if !live() {
        return Err("revoked".into());
    }
    tx.commit()?;
    Ok(result)
}
pub fn publishers(
    dir: &std::path::Path,
    online: bool,
    live: &dyn Fn() -> bool,
) -> crate::Result<Vec<Source>> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_secs();
    load_or_update(
        dir,
        now,
        online,
        |url| {
            let mut bytes = Vec::new();
            super::https::fetch(
                url,
                |chunk| {
                    if bytes.len() + chunk.len() > 4194304 {
                        return Err("catalog too large".into());
                    }
                    bytes.extend_from_slice(chunk);
                    Ok(())
                },
                live,
            )
            .ok()?;
            Some(bytes)
        },
        live,
    )
}
#[cfg(test)]
#[test]
fn persisted_public_sources() -> crate::Result<()> {
    let state = tempfile::tempdir()?;
    let dir = state.path();
    let online = |url: &str| {
        let name = url.split_once("author=")?.1.split_once('&')?.0;
        (name!="Qwen").then(||format!(r#"[{{"id":"{name}/demo","createdAt":"2026-01-02T00:00:00Z"}},{{"id":"other/demo"}}]"#).into_bytes())
    };
    let first = load_or_update(dir, 100, true, online, &|| true)?;
    assert_eq!(first.iter().filter(|s| s.unavailable).count(), 1);
    assert_eq!(first.iter().map(|s| s.entries.len()).sum::<usize>(), 4);
    let cached = load_or_update(dir, 86499, true, |_| panic!(), &|| true)?;
    assert_eq!(cached.iter().filter(|s| s.unavailable).count(), 1);
    assert!(
        cached
            .iter()
            .any(|s| s.publisher == "Qwen" && s.unavailable)
    );
    assert_eq!(cached[0].entries[0].created_at, "2026-01-02");
    let offline = load_or_update(dir, 86500, true, |_| None, &|| true)?;
    assert!(offline.iter().all(|s| s.unavailable));
    assert_eq!(offline[0].at, Some(100));
    assert_eq!(offline[0].entries.len(), 1);
    assert!(load_or_update(dir, 86501, true, online, &|| false).is_err());
    assert_eq!(
        load_or_update(dir, 86502, false, |_| panic!(), &|| true)?[0].at,
        Some(100)
    );
    let reopened = load_or_update(dir, 86503, false, |_| panic!(), &|| true)?;
    assert!(reopened.iter().all(|s| s.unavailable));
    let recovered = load_or_update(dir, 86504, true, online, &|| true)?;
    assert_eq!(recovered.iter().filter(|s| s.unavailable).count(), 1);
    assert_eq!(recovered[0].at, Some(86504));
    Ok(())
}
#[cfg(test)]
#[test]
#[ignore = "explicit anonymous queries to five fixed public publisher feeds"]
fn live_public_sources() -> crate::Result<()> {
    let state = tempfile::tempdir()?;
    let list = publishers(state.path(), true, &|| true)?;
    for feed in &list {
        println!(
            "{} accepted={} unavailable={}",
            feed.publisher,
            feed.entries.len(),
            feed.unavailable
        )
    }
    assert!(
        list.iter()
            .all(|s| !s.unavailable && !s.entries.is_empty() && s.entries.len() <= 80)
    );
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn offline_and_bad_sources_keep_last_snapshot() {
        let mut c = Cache::default();
        c.refresh(false, 0, |_| panic!());
        let mut seen = 0;
        assert!(
            c.refresh(true, 1, |url| {
                assert!(url.ends_with("&sort=createdAt&direction=-1&limit=80"));
                let org = PUBLISHERS[seen];
                seen += 1;
                assert!(url.contains(&format!("author={org}&")));
                Some(format!(r#"[{{"id":"{org}/demo"}},{{"id":"other/demo"}}]"#).into_bytes())
            })
            .is_empty()
        );
        assert_eq!(seen, 5);
        c.refresh(true, 86400, |_| panic!());
        assert_eq!(c.refresh(true, 86401, |_| None), PUBLISHERS);
        let excess = serde_json::to_vec(&vec![serde_json::json!({"id":"Qwen/new"}); 81]).unwrap();
        assert_eq!(c.refresh(true, 86402, |_| Some(excess.clone())), PUBLISHERS);
        assert_eq!(c.entries("Qwen").len(), 1);
        assert_eq!(c.entries("Qwen")[0].id, "Qwen/demo");
        assert_eq!(
            c.refresh(true, 86403, |_| Some(
                br#"[{"id":"Qwen/current"}]"#.to_vec()
            ))
            .len(),
            4
        );
        assert_eq!(c.entries("Qwen")[0].id, "Qwen/current");
        assert_eq!(c.entries("Wan-AI")[0].id, "Wan-AI/demo");
    }
}
