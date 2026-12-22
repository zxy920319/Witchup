//! Ordered writer. Sampling and revocation never wait for SQLite.
use super::{Local, timeline::Point};
use rusqlite::{Connection, params};
use std::collections::VecDeque;
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, SyncSender},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const DAY: u64 = 86_400_000;
pub(super) type Source = [u8; 32];
pub(super) const LOCAL: Source = [0; 32];
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
fn prune(c: &Connection, at: u64) -> rusqlite::Result<()> {
    c.execute(
        "DELETE FROM points WHERE at < ?1 OR at > ?2",
        params![at.saturating_sub(DAY), at + 5000],
    )?;
    Ok(())
}
fn open(path: &Path) -> rusqlite::Result<Connection> {
    let c = Connection::open(path)?;
    c.busy_timeout(Duration::from_millis(500))?;
    c.execute_batch("PRAGMA secure_delete=ON;
 CREATE TABLE IF NOT EXISTS points(source BLOB NOT NULL,at INTEGER NOT NULL,sample TEXT NOT NULL,PRIMARY KEY(source,at)) WITHOUT ROWID;
 CREATE INDEX IF NOT EXISTS expiry ON points(at);")?;
    prune(&c, now())?;
    Ok(c)
}
enum Job {
    Save(Source, Point),
    Read(Source, mpsc::Sender<rusqlite::Result<VecDeque<Point>>>),
    Clear(mpsc::Sender<bool>),
}
#[derive(Clone)]
pub(super) struct Archive {
    tx: SyncSender<Job>,
    failed: Arc<AtomicBool>,
}
impl Archive {
    fn start(path: PathBuf) -> Self {
        let (tx, rx) = mpsc::sync_channel(64);
        let failed = Arc::new(AtomicBool::new(false));
        let flag = failed.clone();
        let _ = std::thread::Builder::new()
            .name("resource-history".into())
            .spawn(move || {
                let mut conn = None;
                loop {
                    let job = match rx.recv_timeout(Duration::from_secs(60)) {
                        Ok(j) => Some(j),
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                        Err(mpsc::RecvTimeoutError::Timeout) => None,
                    };
                    if conn.is_none() {
                        if job.is_none() && !path.exists() {
                            continue;
                        }
                        conn = open(&path).ok();
                    }
                    let Some(c) = conn.as_ref() else {
                        flag.store(true, Ordering::Relaxed);
                        continue;
                    };
                    let ok = match job {
                        Some(Job::Save(source, p)) => save(c, source, p, now()).is_ok(),
                        Some(Job::Read(source, reply)) => {
                            let _ = reply.send(read(c, source, now()));
                            true
                        }
                        Some(Job::Clear(reply)) => {
                            let ok = c.execute("DELETE FROM points", []).is_ok();
                            let _ = reply.send(ok);
                            if ok {
                                flag.store(false, Ordering::Relaxed)
                            }
                            ok
                        }
                        None => prune(c, now()).is_ok(),
                    };
                    if !ok {
                        flag.store(true, Ordering::Relaxed);
                        conn = None
                    }
                }
            });
        Self { tx, failed }
    }
    pub(super) fn record(&self, source: Source, p: Point) {
        if self.tx.try_send(Job::Save(source, p)).is_err() {
            self.failed.store(true, Ordering::Relaxed)
        }
    }
    pub(super) fn load(&self, source: Source) -> Option<VecDeque<Point>> {
        let (tx, rx) = mpsc::channel();
        self.tx.try_send(Job::Read(source, tx)).ok()?;
        rx.recv_timeout(Duration::from_secs(2)).ok()?.ok()
    }
    pub(super) fn failed(&self) -> bool {
        self.failed.load(Ordering::Relaxed)
    }
}
fn save(c: &Connection, source: Source, p: Point, at: u64) -> rusqlite::Result<()> {
    prune(c, at)?;
    if p.at >= at.saturating_sub(DAY) && p.at <= at + 5000 {
        c.execute(
            "INSERT OR REPLACE INTO points VALUES(?1,?2,?3)",
            params![
                source.as_slice(),
                p.at,
                serde_json::to_string(&p)
                    .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?
            ],
        )?;
    }
    Ok(())
}
fn read(c: &Connection, source: Source, at: u64) -> rusqlite::Result<VecDeque<Point>> {
    prune(c, at)?;
    let mut stmt = c.prepare("SELECT sample FROM points WHERE source=?1 ORDER BY at")?;
    stmt.query_map([source.as_slice()], |row| {
        let raw: String = row.get(0)?;
        serde_json::from_str(&raw).map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(e))
        })
    })?
    .collect()
}
impl Local {
    pub fn with_history(dir: &Path) -> Self {
        Self {
            archive: Some(Archive::start(dir.join("resource-history.sqlite3"))),
            ..Default::default()
        }
    }
    pub fn clear_history(&self) -> bool {
        if self.cancellable().is_some() {
            return false;
        }
        let Some(a) = &self.archive else { return false };
        let (tx, rx) = mpsc::channel();
        a.tx.try_send(Job::Clear(tx)).is_ok()
            && rx.recv_timeout(Duration::from_secs(2)).unwrap_or(false)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn survives_restart_and_expires_by_source() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("stats");
        let at = now();
        let c = open(&path).unwrap();
        for (src, t) in [
            (LOCAL, at - DAY + 10),
            (LOCAL, at - 100),
            ([2; 32], at - 20),
        ] {
            save(
                &c,
                src,
                Point {
                    at: t,
                    cpu: Some(0.),
                    vram: Some(8.),
                    ..Default::default()
                },
                at,
            )
            .unwrap()
        }
        drop(c);
        let c = open(&path).unwrap();
        let rows = read(&c, LOCAL, at + 11).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].vram, Some(8.));
        assert_eq!(rows[0].cpu, Some(0.));
        assert_eq!(read(&c, [2; 32], at + 11).unwrap()[0].at, at - 20);
        assert!(read(&c, [3; 32], at + 11).unwrap().is_empty());
        assert!(read(&c, LOCAL, at + DAY).unwrap().is_empty());
    }
    #[test]
    fn stop_preserves_clear_orders_after_queued_writes() {
        let d = tempfile::tempdir().unwrap();
        let mut l = Local::with_history(d.path());
        l.start();
        let a = l.archive.as_ref().unwrap().clone();
        a.record(
            LOCAL,
            Point {
                at: now(),
                ..Default::default()
            },
        );
        assert!(!l.clear_history());
        l.stop();
        assert_eq!(a.load(LOCAL).unwrap().len(), 1);
        assert!(l.clear_history());
        assert!(a.load(LOCAL).unwrap().is_empty());
    }
}
