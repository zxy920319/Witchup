//! Explicit account query only. Never copy a CLI response, account identity or
//! provider text into the dispatch history. A desktop account is not a project.
use super::{Package, Result, Tool, Workspace};
use serde_json::{Value, json};
use std::time::SystemTime;

pub(super) const ARGS: &[&str] = &["usage", "--json"];

fn project(bytes: &[u8]) -> Result<Value> {
    crate::unique::check(bytes)?;
    let v: Value = serde_json::from_slice(bytes)?;
    if v["command"]["name"] != "usage"
        || v["status"] != "SUCCESS"
        || v["num_turns"] != 0
        || v["usage"]["total_tokens"] != 0
    {
        return Err("unsupported usage response".into());
    }
    let mut windows = vec![];
    let groups = v["command"]["data"]["groups"]
        .as_array()
        .ok_or("missing groups")?;
    for group in groups {
        for b in group["buckets"].as_array().ok_or("missing buckets")? {
            // A reviewed model family and period, never arbitrary provider labels.
            let (id, period) = match (b["id"].as_str(), b["window"].as_str()) {
                (Some("gemini-weekly"), Some("weekly")) => ("gemini-weekly", "weekly"),
                _ => continue,
            };
            let remaining = if b["remaining_fraction"].is_null() {
                None
            } else {
                Some(
                    b["remaining_fraction"]
                        .as_f64()
                        .filter(|n| (0.0..=1.0).contains(n))
                        .ok_or("invalid fraction")?
                        * 100.,
                )
            };
            let reset = if b["reset_time"].is_null() {
                None
            } else {
                Some(
                    time::OffsetDateTime::parse(
                        b["reset_time"].as_str().ok_or("invalid timestamp")?,
                        &time::format_description::well_known::Rfc3339,
                    )?
                    .unix_timestamp(),
                )
            };
            windows.push(
                json!({"id":id,"period":period,"remainingPercent":remaining,"resetsAt":reset}),
            );
        }
    }
    if windows.len() != 1 {
        return Err("no unique supported quota window".into());
    }
    Ok(
        json!({"version":super::pinned_version(Tool::Agy)?,"windows":windows,
        "recordedAt":SystemTime::UNIX_EPOCH.elapsed()?.as_secs()}),
    )
}

pub fn antigravity(live: impl Fn() -> bool) -> Result<Value> {
    if !live() {
        return Err("cancelled".into());
    }
    let package = Package::verify(Tool::Agy)?;
    let out = Workspace::new()?.run(&package, ARGS, true, &[], |_| Ok(()), &live)?;
    if out.code != 0 || !live() {
        return Err("usage unavailable".into());
    }
    project(&out.stdout)
}

#[test]
fn usage_only_exposes_valid_scoped_numbers() -> Result<()> {
    let mut sample = json!({"status":"SUCCESS","num_turns":0,"usage":{"total_tokens":0},
        "command":{"name":"usage","data":{"groups":[{"description":"private","buckets":[
         {"id":"gemini-weekly","window":"weekly","remaining_fraction":0,"reset_time":"2030-01-01T00:00:00Z"}]}]}}});
    let read = |s: &Value| project(s.to_string().as_bytes());
    let seen = read(&sample)?;
    assert_eq!(seen["windows"][0]["remainingPercent"], 0.0);
    assert!(!seen.to_string().contains("private"));
    let b = "/command/data/groups/0/buckets/0/remaining_fraction";
    *sample.pointer_mut(b).unwrap() = Value::Null;
    assert!(read(&sample)?["windows"][0]["remainingPercent"].is_null());
    *sample.pointer_mut(b).unwrap() = json!(1.5);
    assert!(read(&sample).is_err());
    *sample.pointer_mut(b).unwrap() = json!(0.6);
    assert_eq!(read(&sample)?["windows"][0]["remainingPercent"], 60.);
    sample["num_turns"] = json!(1);
    assert!(read(&sample).is_err());
    assert!(antigravity(|| false).is_err());
    Ok(())
}

#[test]
#[ignore = "explicit local Antigravity account usage, no inference"]
fn installed_read_only_usage() -> Result<()> {
    let v = antigravity(|| true)?;
    eprintln!("{v}");
    Ok(())
}
