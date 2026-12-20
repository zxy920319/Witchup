//! Evaluate supplied bytes, without opening model paths or following links.
//! A filename match is a suggestion, never a verified model identity.
use crate::Result;
use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Deserialize, Debug, PartialEq, Clone, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct Suggestion {
    pub alternative: String,
    pub note: String,
    pub source: String,
}
#[derive(Default)]
pub struct Catalog(BTreeMap<String, Suggestion>);
pub struct Evidence<'a> {
    pub name_precision: Option<String>,
    pub storage_bytes: BTreeMap<String, u64>,
    pub filename_candidate: Option<&'a Suggestion>,
}
fn leaf(name: &str) -> bool {
    name.len() <= 255
        && !name.trim().is_empty()
        && !name.contains(['\\', '/', ':'])
        && !name.ends_with(['.', ' '])
        && !name.chars().any(char::is_control)
}
fn valid_card(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://huggingface.co/") else {
        return false;
    };
    rest.len() <= 512
        && rest.split('/').count() >= 2
        && rest.split('/').all(|segment| {
            !matches!(segment, "" | "." | "..")
                && segment
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        })
}
impl Catalog {
    pub(super) fn len(&self) -> usize {
        self.0.len()
    }
    /// Replace the in-memory view only after validating the entire batch.
    pub fn replace(&mut self, bytes: &[u8]) -> Result<()> {
        if bytes.len() > 2 * 1024 * 1024 {
            return Err("catalog too large".into());
        }
        crate::unique::check(bytes).map_err(|_| "invalid catalog")?;
        let rows: BTreeMap<String, Suggestion> =
            serde_json::from_slice(bytes).map_err(|_| "invalid catalog")?;
        if !(1..=4096).contains(&rows.len()) {
            return Err("invalid size".into());
        }
        let mut next = BTreeMap::new();
        for (name, row) in rows {
            if !leaf(&name)
                || !valid_card(&row.source)
                || [&row.alternative, &row.note]
                    .iter()
                    .any(|s| s.trim().is_empty() || s.len() > 4096 || s.contains('\0'))
                || next.insert(name.to_lowercase(), row).is_some()
            {
                return Err("invalid or ambiguous entry".into());
            }
        }
        self.0 = next;
        Ok(())
    }
    /// Header includes the eight-byte length only, never the weight payload.
    pub fn evaluate(&self, name: &str, header: Option<(&[u8], u64)>) -> Result<Evidence<'_>> {
        if !leaf(name) {
            return Err("expected basename".into());
        }
        let key = name.to_lowercase();
        let storage_bytes = match header {
            None => BTreeMap::new(),
            Some((h, len)) if key.ends_with(".safetensors") => storage(h, len)?,
            _ => return Err("unexpected metadata".into()),
        };
        Ok(Evidence {
            name_precision: super::precision(name, "model"),
            storage_bytes,
            filename_candidate: self.0.get(&key),
        })
    }
}
fn storage(header: &[u8], file_len: u64) -> Result<BTreeMap<String, u64>> {
    if !(9..=24 * 1024 * 1024 + 8).contains(&header.len())
        || u64::from_le_bytes(header[..8].try_into()?) != header.len() as u64 - 8
    {
        return Err("invalid header size".into());
    }
    let payload = file_len
        .checked_sub(header.len() as u64)
        .ok_or("short file")?;
    let data = &header[8..];
    crate::unique::check(data).map_err(|_| "ambiguous tensor header")?;
    #[derive(Deserialize)]
    struct Tensor {
        dtype: String,
        data_offsets: [u64; 2],
    }
    let mut rows: BTreeMap<String, serde_json::Value> =
        serde_json::from_slice(data).map_err(|_| "bad header")?;
    rows.remove("__metadata__");
    if rows.is_empty() || rows.len() > 100000 {
        return Err("invalid tensor count".into());
    }
    let mut ranges = Vec::new();
    for row in rows.into_values() {
        let Tensor {
            dtype,
            data_offsets: [start, end],
        } = serde_json::from_value(row).map_err(|_| "bad tensor")?;
        if start > end
            || end > payload
            || dtype.is_empty()
            || dtype.len() > 24
            || !dtype
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            return Err("invalid range or dtype".into());
        }
        ranges.push((start, end, dtype));
    }
    ranges.sort_unstable();
    let mut cursor = 0;
    let mut totals = BTreeMap::new();
    for (start, end, dtype) in ranges {
        if start != cursor {
            return Err("overlap or gap".into());
        }
        *totals.entry(dtype).or_insert(0) += end - start;
        cursor = end;
    }
    if cursor != payload {
        return Err("unaccounted data".into());
    }
    Ok(totals)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn catalog_matching_and_rollback() -> Result<()> {
        let mut view = Catalog::default();
        let name = "demo-v1.2-fp16.safetensors";
        let row = r#"{"alternative":"Demo v2","note":"candidate","source":"https://huggingface.co/example/demo"}"#;
        let good = format!(r#"{{"{name}":{row}}}"#);
        view.replace(good.as_bytes())?;
        for bad in [
            "{}".into(),
            format!(
                r#"{{"{name}":{row},"demo-v1.2-fp8.safetensors":{}}}"#,
                row.replace("candidate", "")
            ),
            good.replace("https://huggingface.co/example/demo", "http://example.org"),
            good.replace("candidate", ""),
            good.replace("https:", "http:"),
            good.replace("example/demo", "../demo"),
            format!(r#"{{"{name}":{row},"{}":{row}}}"#, name.to_uppercase()),
            format!(r#"{{"{name}":{row},"other":{{}}}}"#),
        ] {
            assert!(view.replace(bad.as_bytes()).is_err());
        }
        let body = br#"{"weight":{"dtype":"BF16","shape":[2],"data_offsets":[0,4]}}"#;
        let h = [&(body.len() as u64).to_le_bytes()[..], body].concat();
        let n = h.len() as u64 + 4;
        let found = view.evaluate(name, Some((&h, n)))?;
        assert_eq!(found.name_precision.as_deref(), Some("fp16"));
        assert_eq!(found.storage_bytes["BF16"], 4);
        assert_eq!(found.filename_candidate.unwrap().alternative, "Demo v2");
        assert!(
            view.evaluate("demo-v1.2-fp8.safetensors", None)?
                .filename_candidate
                .is_none()
        );
        for len in [0, n - 1, n + 1] {
            assert!(view.evaluate(name, Some((&h, len))).is_err())
        }
        assert!(view.evaluate(name, Some((&h[1..], n))).is_err());
        Ok(())
    }
}
