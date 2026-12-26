//! An explicit, process-local grant for one file. No path or baseline is persisted.
use super::*;
use std::{
    collections::BTreeSet,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

const CHANGED: &str = "来源已断开或内容被替换，已停止跟踪。请重新选择文件。";

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

pub struct Tracking {
    path: PathBuf,
    identity: [u8; 32],
    stamp: (u64, SystemTime),
    baseline: usize,
    session: String,
    version: i64,
    status: Value,
}

impl Tracking {
    pub fn start(dir: &Path, path: &Path) -> Result<(Self, Value), String> {
        let file = selected(path)?;
        let identity = crate::review::checkout_identity(&file).map_err(|_| DENIED)?;
        let mut track = Self {
            path: path.into(),
            identity,
            stamp: (0, UNIX_EPOCH),
            baseline: 0,
            session: String::new(),
            version: 0,
            status: json!({"started":now(),"active":true}),
        };
        let report = track.refresh(dir, file, true)?.ok_or(MISSING)?;
        Ok((track, report))
    }

    pub fn status(&self) -> &Value {
        &self.status
    }

    pub fn tick(&mut self, dir: &Path) -> Result<(), String> {
        let file = selected(&self.path).map_err(|_| CHANGED)?;
        if crate::review::checkout_identity(&file).map_err(|_| CHANGED)? != self.identity {
            return Err(CHANGED.into());
        }
        self.refresh(dir, file, false)?;
        Ok(())
    }

    // Idle ticks only stat the pinned entry. On change, keep WI-068's full
    // prefix verification, decoding only new events. Capture the length before
    // reading so a concurrent append always gets a subsequent tick.
    fn refresh(
        &mut self,
        dir: &Path,
        mut file: File,
        first: bool,
    ) -> Result<Option<Value>, String> {
        let meta = file.metadata().map_err(|_| CHANGED)?;
        let stamp = (meta.len(), meta.modified().map_err(|_| CHANGED)?);
        if !first && self.stamp == stamp {
            self.status["checked"] = now().into();
            return Ok(None);
        }
        let mut c = store::db(dir).map_err(|_| DB)?;
        let loc = locator(&self.path);
        let old = if first {
            None
        } else {
            Some(
                store::get(&c, &self.session)
                    .map_err(|_| DB)?
                    .filter(|s| s["_locator"] == loc && s["version"] == self.version)
                    .ok_or(STALE)?,
            )
        };
        let mut s = parse::read_to(&mut file, old.as_ref(), stamp.0, true)?;
        let session = s["session"].as_str().ok_or(MISSING)?;
        if s["_state"]["mixed"] == true || (!first && session != self.session) {
            return Err(CHANGED.into());
        }
        let prev = match old {
            Some(old) => old,
            None => store::get(&c, session)
                .map_err(|_| DB)?
                .unwrap_or(Value::Null),
        };
        self.session = session.to_owned();
        if first {
            self.baseline = s["rows"].as_array().ok_or(INVALID)?.len();
        }
        if s["rows"].as_array().ok_or(INVALID)?.len() < self.baseline {
            return Err(CHANGED.into());
        }
        s["_locator"] = loc.into();
        carry(&mut s, &prev);
        cancel(&self.session);
        store::write(&mut c, &mut s, prev["version"].as_i64().unwrap_or(0)).map_err(|_| STALE)?;
        self.stamp = stamp;
        // Prefix verification reads the committed prefix, then read_to
        // consumes the suffix. An unterminated JSON value needs a full reparse.
        let verified_again = if !first && prev["_state"]["unterminated"] == true {
            prev["_state"]["offset"].as_u64().unwrap_or(0)
        } else {
            0
        };
        self.status["bytesRead"] = self.status["bytesRead"]
            .as_u64()
            .unwrap_or(0)
            .saturating_add(stamp.0)
            .saturating_add(verified_again)
            .into();
        let progress = &s["_state"];
        let checked = now();
        self.status["checked"] = checked.into();
        self.status["updated"] = checked.into();
        self.status["event"] = progress["last_event"].clone();
        self.status["pending"] = json!(
            progress["offset"] != stamp.0
                || progress["failures"].as_u64().unwrap_or(0) > 0
                || progress["tools"]
                    .as_array()
                    .is_some_and(|tools| !tools.is_empty())
        );
        self.status["session"] = self.session.clone().into();
        self.status["from"] = self.baseline.into();
        self.update(&s);
        Ok(first.then(|| view(&s)))
    }

    // Recompute from the committed rows after a manual correction as well.
    pub fn update(&mut self, report: &Value) {
        if report["session"] != self.session {
            return;
        }
        let Some(rows) = report["rows"]
            .as_array()
            .and_then(|r| r.get(self.baseline..))
        else {
            return;
        };
        let tests: Vec<_> = rows
            .iter()
            .filter(|r| r["category"] == "测试")
            .cloned()
            .collect();
        let failures: BTreeSet<_> = rows
            .iter()
            .filter(|r| r["failures"].as_u64().unwrap_or(0) > 0)
            .filter_map(|r| r["turn"].as_u64())
            .collect();
        self.version = report["version"].as_i64().unwrap_or(0);
        self.status["version"] = self.version.into();
        self.status["added"] = json!(sum(rows, "total"));
        self.status["responses"] = rows.len().into();
        self.status["testTokens"] = json!(sum(&tests, "total"));
        self.status["tests"] = tests.len().into();
        self.status["failedTurns"] = json!(failures);
    }
}
