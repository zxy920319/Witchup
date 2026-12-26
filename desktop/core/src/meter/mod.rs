mod analysis;
mod parse;
mod store;
mod tracking;
pub use tracking::Tracking;
#[cfg(test)]
pub(crate) mod tests;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs::File,
    path::Path,
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

const STALE: &str = "会话已更新或移除，请重新读取。";
/// A session lookup cannot reopen a transcript, create a database, or
/// default to a different session if the selected record was removed.
pub(crate) fn for_session(dir: &Path, id: &str) -> Option<Value> {
    if id.len() != 64 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let c = rusqlite::Connection::open_with_flags(
        crate::names::db_path(dir),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .ok()?;
    store::get(&c, id).ok().flatten()
}
const DB: &str = "无法读取或保存本机用量，请检查数据目录。";
const INVALID: &str = "用量请求无效。";
const MISSING: &str = "缺少可信的 Codex 会话标识，无法计量。";
const METRICS: [&str; 7] = [
    "input",
    "cached",
    "uncached",
    "output",
    "reasoning",
    "total",
    "net",
];
const CATEGORIES: [&str; 7] = ["开发", "修复", "测试", "环境", "协作", "重试", "未归类"];
static JOBS: LazyLock<Mutex<HashMap<String, Arc<AtomicBool>>>> = LazyLock::new(Default::default);

fn sum(rows: &[Value], k: &str) -> Option<u64> {
    if rows.is_empty() {
        return None;
    }
    rows.iter().try_fold(0u64, |acc, r| {
        acc.checked_add(r[k].as_u64()?).filter(|n| *n < 1 << 53)
    })
}
fn view(s: &Value) -> Value {
    let rows = s["rows"].as_array().expect("meter rows");
    let mut totals = json!({});
    for k in METRICS {
        totals[k] = json!(sum(rows, k))
    }
    json!({"session":s["session"],"version":s["version"],"rows":rows,"totals":totals,
           "complete":s["complete"]==true && totals.as_object().unwrap().values().all(Value::is_number),
           "warnings":s["warnings"],"preview":analysis::preview(rows)})
}

fn label(row: &mut Value, v: &Value) {
    for key in [
        "issue",
        "category",
        "manual",
        "basis",
        "confidence",
        "advice",
    ] {
        row[key] = v[key].clone()
    }
    if !row["issue"].is_string() {
        row["issue"] = json!("未归类")
    }
    if !row["category"].is_string() {
        row["category"] = json!("未归类")
    }
    row["manual"] = json!(v["manual"] == true);
}
fn carry(s: &mut Value, old: &Value) {
    let by_id: HashMap<_, _> = old["rows"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| Some((row["id"].as_str()?, row)))
        .collect();
    for r in s["rows"].as_array_mut().unwrap() {
        let prev = by_id
            .get(r["id"].as_str().unwrap_or(""))
            .copied()
            .filter(|o| {
                METRICS
                    .into_iter()
                    .chain(["tools", "failures", "turn", "model", "at"])
                    .all(|k| o[k] == r[k])
            });
        label(r, prev.unwrap_or(&Value::Null));
    }
}
fn cancel(id: &str) {
    if let Ok(jobs) = JOBS.lock()
        && let Some(stop) = jobs.get(id)
    {
        stop.store(true, Ordering::Release)
    }
}
fn merge_labels(s: &mut Value, labels: Vec<Value>) {
    let by_id: HashMap<_, _> = labels
        .iter()
        .filter_map(|v| Some((v["id"].as_str()?, v)))
        .collect();
    for row in s["rows"].as_array_mut().unwrap() {
        if row["manual"] != true
            && let Some(v) = by_id.get(row["id"].as_str().unwrap_or(""))
        {
            label(row, v)
        }
    }
}

// Adapters receive an already-authorized handle, never a directory or a
// provider credential. A hook stream cannot stand in for native counters.
type Reader = fn(File, Option<&Value>) -> Result<Value, String>;
fn adapter(harness: &Value) -> Result<Reader, String> {
    match harness {
        Value::Null => Ok(parse::read),
        Value::String(s) if s == "codex" => Ok(parse::read),
        _ => Err("此工具尚未提供可靠的用量，无法计量。".into()),
    }
}

// An explicit local file selection is the only import authority. A saved
// snapshot is never a capability to reopen a path later.
pub fn execute(dir: &Path, q: &Value, selection: Option<&Path>) -> Result<Value, String> {
    let action = q["action"].as_str().ok_or(INVALID)?;
    let id = q["session"].as_str().unwrap_or("");
    if !id.is_empty() && (id.len() != 64 || !id.bytes().all(|b| b.is_ascii_hexdigit())) {
        return Err(INVALID.into());
    }
    if action == "cancel" {
        cancel(id);
        return Ok(Value::Null);
    }
    let reader = adapter(&q["harness"])?;
    let mut c = store::db(dir).map_err(|_| DB)?;
    if action == "list" {
        return store::list(&c).map_err(|_| DB.into());
    }
    if matches!(action, "import" | "rebuild") {
        let path = selection.ok_or(DENIED)?;
        let file = selected(path)?;
        let loc = locator(path);
        let old = store::previous(&c, &loc).map_err(|_| DB)?;
        let mut s = reader(file, old.as_ref().filter(|_| action == "import"))?;
        let session = s["session"]
            .as_str()
            .filter(|s| s.len() == 64)
            .ok_or(MISSING)?
            .to_owned();
        let prev = match old {
            Some(p) if p["session"] == session => p,
            _ => store::get(&c, &session)
                .map_err(|_| DB)?
                .unwrap_or(Value::Null),
        };
        s["_locator"] = loc.into();
        carry(&mut s, &prev);
        cancel(&session);
        store::write(&mut c, &mut s, prev["version"].as_i64().unwrap_or(0)).map_err(|_| STALE)?;
        return Ok(view(&s));
    }
    if action == "read" {
        return Ok(store::get(&c, id)
            .map_err(|_| DB)?
            .as_ref()
            .map_or(Value::Null, view));
    }
    let version = q["version"]
        .as_i64()
        .filter(|n| *n > 0 && !id.is_empty())
        .ok_or(INVALID)?;
    let mut s = store::get(&c, id)
        .map_err(|_| DB)?
        .filter(|s| s["version"] == version)
        .ok_or(STALE)?;
    match action {
        "forget" => {
            cancel(id);
            if c.execute(
                "DELETE FROM meter_sessions WHERE session=? AND revision=?",
                rusqlite::params![id, version],
            )
            .map_err(|_| DB)?
                != 1
            {
                return Err(STALE.into());
            }
            return Ok(Value::Null);
        }
        "correct" => {
            let issue = q["issue"].as_str().unwrap_or("").trim();
            if issue.is_empty()
                || issue.chars().count() > 48
                || issue.chars().any(char::is_control)
                || !CATEGORIES.contains(&q["category"].as_str().unwrap_or(""))
            {
                return Err(INVALID.into());
            }
            let row = s["rows"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|r| r["id"] == q["id"])
                .ok_or(STALE)?;
            label(
                row,
                &json!({"issue":issue,"category":q["category"],"manual":true}),
            );
        }
        "analyze" => {
            let token = Arc::new(AtomicBool::new(false));
            {
                let mut jobs = JOBS.lock().map_err(|_| DB)?;
                if jobs.contains_key(id) {
                    return Err("本次会话正在分析。".into());
                }
                jobs.insert(id.to_owned(), token.clone());
            }
            let result = analysis::analyze(
                s["rows"].as_array().unwrap(),
                q["endpoint"].clone(),
                q["model"].as_str().unwrap_or(""),
                &token,
            );
            JOBS.lock().map_err(|_| DB)?.remove(id);
            if token.load(Ordering::Acquire) {
                return Err("分析已取消。".into());
            }
            merge_labels(&mut s, result?);
        }
        _ => return Err(INVALID.into()),
    }
    store::write(&mut c, &mut s, version).map_err(|_| STALE)?;
    Ok(view(&s))
}

const DENIED: &str = "请选择本机普通的 Codex JSONL 文件，不能使用链接或远程目录。";
fn locator(path: &Path) -> String {
    format!("{:x}", Sha256::digest(path.as_os_str().as_encoded_bytes()))
}
fn selected(path: &Path) -> Result<File, String> {
    let _pins = crate::scan::local_directory(path.parent().ok_or(DENIED)?).map_err(|_| DENIED)?;
    if !path
        .extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("jsonl"))
        || path.file_name().unwrap().to_string_lossy().contains(':')
    {
        return Err(DENIED.into());
    }
    open(path).map_err(|_| DENIED.into())
}
fn open(path: &Path) -> crate::Result<File> {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    use windows_sys::Win32::Storage::FileSystem::*;
    // A live Codex session may be appending. Hold the entry against rename.
    let f = File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    let m = f.metadata()?;
    if !m.is_file()
        || m.file_attributes()
            & (FILE_ATTRIBUTE_REPARSE_POINT
                | FILE_ATTRIBUTE_OFFLINE
                | FILE_ATTRIBUTE_RECALL_ON_OPEN
                | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS)
            != 0
        || crate::scan::links(&f)? != 1
    {
        return Err("file".into());
    }
    Ok(f)
}
