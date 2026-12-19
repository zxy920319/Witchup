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
#[derive(Deserialize, Debug)]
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
