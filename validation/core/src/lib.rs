//! Isolated experiments. No ambient grant is restored on startup.
use rusqlite::{Connection, Result, params};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Default)]
pub struct Gate(AtomicU64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Permit(u64, u64);
static NEXT: AtomicU64 = AtomicU64::new(1);
impl Gate {
    // One writer (host event loop), multiple collectors. Even epochs deny.
    pub fn authorize(&self) -> Permit {
        let next = NEXT.fetch_add(2, Ordering::SeqCst);
        self.0.store(next, Ordering::SeqCst);
        Permit(next, std::process::id() as u64)
    }
    pub fn revoke(&self) {
        self.0.fetch_and(!1, Ordering::SeqCst);
    }
    pub fn accepts(&self, p: Permit) -> bool {
        self.0.load(Ordering::SeqCst) == p.0 && p.1 == std::process::id() as u64
    }
}

pub fn control(dir: &Path) -> Result<Connection> {
    let c = Connection::open(dir.join("witchup.db"))?;
    c.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL;
    CREATE TABLE IF NOT EXISTS intents(id TEXT PRIMARY KEY, version INTEGER, object TEXT, recovery TEXT, state TEXT);
    CREATE TABLE IF NOT EXISTS audit(event TEXT);")?;
    Ok(c)
}
#[derive(Debug, PartialEq)]
pub enum Decision {
    Denied,
    New,
    Reconcile,
}
pub fn begin(db: &Connection, gate: &Gate, p: Permit, id: &str) -> Result<Decision> {
    if !gate.accepts(p) {
        return Ok(Decision::Denied);
    }
    let n = db.execute(
        "INSERT INTO intents VALUES(?1,1,'fixture','backup','intent') ON CONFLICT(id) DO NOTHING",
        params![id],
    )?;
    Ok(if n == 1 {
        Decision::New
    } else {
        Decision::Reconcile
    })
}

#[test]
fn av14_same_request_across_restart() -> Result<()> {
    let dir = tempfile::tempdir().unwrap();
    let db = control(dir.path())?;
    let gate = Gate::default();
    let p = gate.authorize();
    gate.revoke();
    assert_eq!(begin(&db, &gate, p, "one")?, Decision::Denied);
    assert_eq!(db.total_changes(), 0);
    let p = gate.authorize();
    assert_eq!(begin(&db, &gate, p, "one")?, Decision::New);
    drop(db);
    let db = control(dir.path())?;
    let fresh = Gate::default();
    assert_eq!(begin(&db, &fresh, p, "one")?, Decision::Denied);
    assert_eq!(
        begin(&db, &fresh, fresh.authorize(), "one")?,
        Decision::Reconcile
    );
    assert!(!fresh.accepts(p));
    assert_eq!(db.total_changes(), 0);
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM intents WHERE state='intent'",
            [],
            |r| r.get::<_, i64>(0)
        )?,
        1
    );
    Ok(())
}
