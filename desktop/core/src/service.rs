//! Local status protocol. Sessions never confer a file, command, or configuration grant.
use serde::{Deserialize, Serialize};
use std::io::{self, BufRead, Write};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    action: String,
    epoch: Option<u64>,
}
#[derive(Default)]
pub struct Service {
    epoch: u64,
    online: bool,
}
#[derive(Serialize, Debug)]
pub struct Reply {
    pub code: &'static str,
    pub state: &'static str,
    pub epoch: u64,
    pub actions: &'static [&'static str],
}
const OFF: &[&str] = &["health", "status", "capabilities", "start"];
const ON: &[&str] = &["health", "status", "capabilities", "restart", "stop"];
#[derive(Serialize, Debug)]
pub struct Snapshot {
    pub id: i64,
    pub started: i64,
    pub files: u64,
    pub bytes: u64,
}
pub fn last(dir: &std::path::Path) -> crate::Result<Option<Snapshot>> {
    use rusqlite::OptionalExtension;
    Ok(crate::store::control(dir)?.query_row("SELECT id,started,files,bytes FROM scans WHERE status='complete' ORDER BY id DESC LIMIT 1",[],|r|Ok(Snapshot{id:r.get(0)?,started:r.get(1)?,files:r.get(2)?,bytes:r.get(3)?})).optional()?)
}
impl Service {
    pub fn bound_status(&self, raw: &[u8]) -> bool {
        self.online
            && serde_json::from_slice::<Request>(raw)
                .is_ok_and(|r| r.action == "status" && r.epoch == Some(self.epoch))
    }
    pub fn call(&mut self, raw: &[u8], busy: bool) -> Reply {
        let code = if raw.len() > 4096 {
            "too_large"
        } else if let Ok(q) = serde_json::from_slice::<Request>(raw) {
            match q.action.as_str() {
                "health" | "status" | "capabilities" if q.epoch.is_none() => "ok",
                "start" if q.epoch.is_none() => {
                    if !self.online {
                        self.epoch += 1;
                        self.online = true
                    }
                    "ok"
                }
                "health" | "status" | "capabilities" | "stop" | "restart" => {
                    if !self.online || q.epoch != Some(self.epoch) {
                        "stale_endpoint"
                    } else if q.action == "stop" || q.action == "restart" {
                        if busy {
                            "busy"
                        } else {
                            self.online = q.action == "restart";
                            self.epoch += 1;
                            "ok"
                        }
                    } else {
                        "ok"
                    }
                }
                "startup" | "cancel" | "scan" | "snapshot" | "job" => "native_only",
                _ => "unknown_action",
            }
        } else {
            "invalid_request"
        };
        Reply {
            code,
            epoch: self.epoch,
            state: if !self.online {
                "offline"
            } else if busy {
                "busy"
            } else {
                "ready"
            },
            actions: if self.online { ON } else { OFF },
        }
    }
}
/// One bounded line per request. Drain oversized frames without buffering the rest.
pub fn serve(
    mut input: impl BufRead,
    mut output: impl Write,
    mut call: impl FnMut(&[u8]) -> Reply,
) -> io::Result<()> {
    let mut frame = Vec::with_capacity(4097);
    loop {
        let b = input.fill_buf()?;
        if b.is_empty() && frame.is_empty() {
            return Ok(());
        }
        let n = b.iter().position(|&x| x == b'\n').unwrap_or(b.len());
        let eof = b.is_empty();
        let end = n < b.len();
        frame.extend_from_slice(&b[..n.min(4097 - frame.len())]);
        input.consume(n + usize::from(end));
        if end || eof {
            serde_json::to_writer(&mut output, &call(&frame))?;
            output.write_all(b"\n")?;
            output.flush()?;
            frame.clear();
            if eof {
                return Ok(());
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn failed_runs_do_not_hide_last_success() -> crate::Result<()> {
        let d = tempfile::tempdir()?;
        assert!(last(d.path())?.is_none());
        let c = crate::store::control(d.path())?;
        c.execute(
            "INSERT INTO scans(status,started,files) VALUES('complete',500,23)",
            [],
        )?;
        for _ in 0..55 {
            c.execute(
                "INSERT INTO scans(status) VALUES('interrupted'),('cancelled')",
                [],
            )?;
        }
        let snapshot = last(d.path())?.unwrap();
        assert_eq!((snapshot.started, snapshot.files), (500, 23));
        Ok(())
    }
    #[test]
    fn stdin_edges() -> io::Result<()> {
        let mut s = Service::default();
        let payload = format!(
            "{{\n{}\n{{\"action\":\"bad\"}}\n{{\"action\":\"scan\"}}\n{{\"action\":\"status\",\"root\":\"private\"}}\n{{\"action\":\"health\"}}",
            "x".repeat(90000)
        );
        let mut out = Vec::new();
        serve(
            io::BufReader::with_capacity(19, payload.as_bytes()),
            &mut out,
            |b| s.call(b, false),
        )?;
        let result = String::from_utf8(out).unwrap();
        assert!(!result.contains("private"));
        let codes: Vec<_> = result
            .lines()
            .map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap()["code"].clone())
            .collect();
        assert_eq!(
            codes,
            [
                "invalid_request",
                "too_large",
                "unknown_action",
                "native_only",
                "invalid_request",
                "ok"
            ]
        );
        Ok(())
    }
    #[test]
    fn concurrent_lifecycle() {
        let s = std::sync::Mutex::new(Service::default());
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    assert_eq!(
                        s.lock()
                            .unwrap()
                            .call(br#"{"action":"start"}"#, false)
                            .epoch,
                        1
                    )
                });
            }
        });
        let mut s = s.into_inner().unwrap();
        let restart = br#"{"action":"restart","epoch":1}"#;
        assert_eq!(s.call(restart, true).code, "busy");
        assert_eq!(s.call(restart, false).epoch, 2);
        assert_eq!(s.call(restart, false).code, "stale_endpoint");
        assert_eq!(
            s.call(br#"{"action":"stop","epoch":2}"#, false).state,
            "offline"
        );
        assert_eq!(
            s.call(br#"{"action":"status","epoch":2}"#, false).code,
            "stale_endpoint"
        );
    }
}
