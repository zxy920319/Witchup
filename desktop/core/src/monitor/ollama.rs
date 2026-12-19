//! One explicit read of the local runtime, independent of model inference.
use serde::{Deserialize, Serialize};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
#[derive(Deserialize)]
struct List {
    models: Vec<Model>,
}
#[derive(Deserialize)]
struct Model {
    name: String,
}
#[derive(Serialize)]
pub struct Resident {
    pub names: Vec<String>,
    pub at_ms: u64,
}
fn parse(bytes: &[u8]) -> Option<Vec<String>> {
    let list: List = serde_json::from_slice(bytes).ok()?;
    if list.models.len() > 128 {
        return None;
    }
    let mut names = Vec::new();
    for m in list.models {
        if m.name.is_empty()
            || m.name.len() > 160
            || !m
                .name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.:/".contains(&b))
        {
            return None;
        }
        names.push(m.name)
    }
    names.sort();
    names.dedup();
    Some(names)
}
pub fn read(active: impl Fn() -> bool) -> Option<Resident> {
    let url = url::Url::parse("http://127.0.0.1:11434/api/ps").ok()?;
    let at_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_millis() as u64;
    let data = crate::model_http::request(&url, Duration::from_secs(3), &active).ok()?;
    let names = parse(&data)?;
    active().then_some(Resident { names, at_ms })
}
#[test]
fn only_model_names_leave_the_adapter() {
    assert_eq!(
        parse(br#"{"models":[{"name":"demo:7b","details":"private"}]}"#).unwrap(),
        ["demo:7b"]
    );
    assert_eq!(parse(br#"{"models":[]}"#).unwrap().len(), 0);
    assert!(parse(br#"{"error":"private"}"#).is_none());
    assert!(parse(br#"{"models":[{"name":"invalid name"}]}"#).is_none());
}
