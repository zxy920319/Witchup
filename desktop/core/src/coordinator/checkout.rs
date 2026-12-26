//! A lease assignment covers the host-verified checkout only. Ending the
//! assignment never authorizes deleting a tree, branch, cache or session.
use super::*;
use crate::delegation::{Capability, Request};

impl Ledger {
    pub(super) fn checkout_schema(db: &Connection) -> Result<()> {
        let migration = (!db.table_exists(None, "cache_leases")?)
            .then(|| db.unchecked_transaction())
            .transpose()?;
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS checkout_assignments(
            execution BLOB PRIMARY KEY NOT NULL REFERENCES turns(execution),
            root BLOB NOT NULL, binding BLOB NOT NULL, proof BLOB NOT NULL,
            registered INTEGER NOT NULL DEFAULT(unixepoch()), released INTEGER);
            CREATE UNIQUE INDEX IF NOT EXISTS active_checkout ON checkout_assignments(root)
            WHERE released IS NULL;
CREATE TABLE IF NOT EXISTS cache_leases(
 execution BLOB PRIMARY KEY NOT NULL REFERENCES checkout_assignments(execution),
 lease INTEGER NOT NULL, root BLOB NOT NULL, ended INTEGER);
CREATE TRIGGER IF NOT EXISTS cache_lease_start AFTER INSERT ON checkout_assignments
BEGIN INSERT INTO cache_leases(execution,lease,root,ended)
 SELECT NEW.execution,lease,NEW.root,NEW.released FROM turns WHERE execution=NEW.execution; END;
CREATE TRIGGER IF NOT EXISTS cache_lease_end AFTER UPDATE OF released ON checkout_assignments
BEGIN UPDATE cache_leases SET ended=NEW.released WHERE execution=NEW.execution; END;
CREATE TABLE IF NOT EXISTS tree_holds(
root BLOB PRIMARY KEY NOT NULL, seal BLOB NOT NULL, token TEXT UNIQUE NOT NULL,phase TEXT NOT NULL,marker BLOB);
CREATE TRIGGER IF NOT EXISTS parked_checkout BEFORE INSERT ON checkout_assignments
WHEN EXISTS(SELECT 1 FROM tree_holds WHERE root=NEW.root)
BEGIN SELECT RAISE(ABORT,'parked checkout'); END;",
        )?;
        if let Some(tx) = migration {
            db.execute_batch("INSERT OR IGNORE INTO cache_leases(execution,lease,root,ended)
                SELECT a.execution,t.lease,a.root,a.released FROM checkout_assignments a JOIN turns t USING(execution);")?;
            tx.commit()?;
        }
        Ok(())
    }

    pub(crate) fn require_idle(state: &Path, parents: &[std::fs::File]) -> Result<()> {
        Self::require_available(state, parents, false)
    }
    pub(crate) fn require_available(
        state: &Path,
        parents: &[std::fs::File],
        own_hold: bool,
    ) -> Result<()> {
        let db = Self::open(state)?;
        Self::idle_in(&db.0, parents, own_hold)
    }

    pub(crate) fn idle_in(
        db: &Connection,
        parents: &[std::fs::File],
        own_hold: bool,
    ) -> Result<()> {
        let mut query = db.prepare(
            "SELECT EXISTS(SELECT 1 FROM checkout_assignments a LEFT JOIN turns t ON t.execution=a.execution
            LEFT JOIN cache_leases l ON l.execution=a.execution WHERE a.root=?1 AND
            (a.released IS NULL OR t.lease IS NULL OR t.lease<=0 OR a.released<a.registered
             OR l.lease IS NOT t.lease OR l.ended IS NOT a.released OR l.root IS NOT a.root)) OR
            (?2=0 AND EXISTS(SELECT 1 FROM tree_holds WHERE root=?1))",
        )?;
        for (i, parent) in parents.iter().enumerate() {
            let id = crate::review::checkout_identity(parent)?;
            if query.query_row(params![id, own_hold && i + 1 == parents.len()], |row| {
                row.get::<_, bool>(0)
            })? {
                return Err("delegated checkout reserved".into());
            }
        }
        Ok(())
    }

    // The existing checkout log is the durable lease journal. Correlate an
    // output with a released task only if its last write falls in the lease.
    // Replaying on scan after a crash neither grants consent nor invents a release.
    pub(crate) fn cache_origin(
        &self,
        parents: &[std::fs::File],
        written: i64,
    ) -> Result<Option<(String, i64, i64)>> {
        Self::idle_in(&self.0, parents, false)?;
        let mut q = self.0.prepare(
            "SELECT lower(hex(a.execution)),t.lease,a.released
            FROM checkout_assignments a JOIN turns t ON a.execution=t.execution
            JOIN cache_leases l ON l.execution=a.execution AND l.lease=t.lease AND l.ended=a.released
            WHERE a.root=? AND ? BETWEEN a.registered AND a.released AND t.lease>0
            ORDER BY a.rowid DESC LIMIT 1",
        )?;
        for parent in parents.iter().rev() {
            let id = crate::review::checkout_identity(parent)?;
            if let Some(record) = q
                .query_row(params![id, written], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                })
                .optional()?
            {
                return Ok(Some(record));
            }
        }
        Ok(None)
    }

    pub(crate) fn released_owner(&self, root: [u8; 32]) -> Result<crate::delegation::Target> {
        let _read = self.history_snapshot()?;
        let (execution,binding):([u8;16],[u8;32])=self.0.query_row(
            "SELECT a.execution,a.binding FROM checkout_assignments a
             JOIN turn_events e ON a.execution=e.execution AND e.kind='verified_change' AND e.ack=1
             JOIN turn_events i ON i.execution=a.execution AND i.kind='apply_intent' AND i.proof=a.proof AND i.ack=1 AND i.seq<e.seq
             WHERE a.root=? AND a.released IS NOT NULL AND a.rowid=(SELECT max(rowid) FROM checkout_assignments WHERE root=a.root)
             AND NOT EXISTS(SELECT 1 FROM turn_events WHERE execution=a.execution AND ack=0)",
             [root],|row|Ok((row.get(0)?,row.get(1)?)))?;
        let req = Request::parse(&self.desktop_frame(execution)?)?;
        let target = req.grant.offer.target;
        if target.execution != execution
            || !target.valid()
            || req.baseline != binding
            || req.grant.offer.capability != Capability::CodexFilterChange
            || self.existing(&req.intent()?)?.is_none()
        {
            return Err("unbound checkout".into());
        }
        Ok(target)
    }
    pub(crate) fn register_checkout(
        &mut self,
        req: &Request,
        physical: Baseline,
        after: [u8; 32],
        live: impl Fn() -> bool,
    ) -> Result<()> {
        let k = req.intent()?;
        if req.grant.offer.capability != Capability::CodexFilterChange
            || !req.grant.offer.target.valid()
            || !live()
            || physical.workspace == [0; 32]
            || physical.fingerprint() != req.baseline
        {
            return Err("unapproved checkout".into());
        }
        let bound = Baseline {
            workspace: k.workspace,
            ..physical
        };
        let proof = bound.commitment(after)?;
        let frame = serde_json::to_vec(req)?;
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let n = tx.execute(
            "INSERT INTO checkout_assignments(execution,root,binding,proof)
            SELECT t.execution,?1,?2,?3 FROM turns t
            JOIN desktop_requests d USING(execution)
            JOIN turn_events e USING(execution)
            WHERE t.execution=?4 AND t.digest=?5 AND t.phase='applying'
            AND t.expires>unixepoch() AND d.frame=?6
            AND e.kind='apply_intent' AND e.ack=1 AND e.proof=?3",
            params![
                physical.workspace,
                req.baseline,
                proof,
                k.execution,
                k.digest,
                frame
            ],
        )?;
        if n != 1 || !live() {
            return Err("checkout registration denied".into());
        }
        tx.commit()?;
        Ok(())
    }

    // Only called after the Client positively confirms withdrawal. A crash,
    // a lost ACK or an uncertain write keeps the physical reservation.
    pub(crate) fn release_checkout(&self, req: &Request, sequence: i64) -> Result<()> {
        let k = req.intent()?;
        if req.grant.offer.capability != Capability::CodexFilterChange
            || self.existing(&k)?.as_deref() != Some("applied")
        {
            return Err("unfinished checkout".into());
        }
        let tx = self.0.unchecked_transaction()?;
        let n=tx.execute("UPDATE checkout_assignments SET released=unixepoch()
            WHERE execution=?1 AND binding=?2 AND released IS NULL
            AND EXISTS(SELECT 1 FROM desktop_requests WHERE execution=?1 AND frame=?3)
            AND EXISTS(SELECT 1 FROM turn_events WHERE execution=?1 AND kind='apply_intent' AND proof=checkout_assignments.proof)
            AND EXISTS(SELECT 1 FROM turn_events WHERE execution=?1 AND kind='verified_change' AND ack=1 AND seq=?4)
            AND NOT EXISTS(SELECT 1 FROM turn_events WHERE execution=?1 AND ack=0)",
            params![k.execution,req.baseline,serde_json::to_vec(req)?,sequence])?;
        if n != 1 {
            return Err("checkout still reserved".into());
        }
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn checkout_state(&self, id: [u8; 16]) -> Result<Option<&'static str>> {
        Ok(self
            .0
            .query_row(
                "SELECT released IS NOT NULL FROM checkout_assignments WHERE execution=?",
                [id],
                |r| r.get::<_, bool>(0),
            )
            .optional()?
            .map(|released| if released { "released" } else { "reserved" }))
    }
}

#[test]
fn cache_origin_replays_releases_and_blocks_uncertain_leases() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("repo");
    std::fs::create_dir_all(root.join("target/debug"))?;
    let pins = crate::scan::local_directory(&root.join("target/debug"))?;
    let id = crate::review::checkout_identity(&pins[pins.len() - 3])?;
    let ledger = Ledger::open(tmp.path())?;
    ledger.0.execute_batch("INSERT INTO turns VALUES(x'01',x'01',zeroblob(16),x'01',x'01',x'01',12,1,'applied',NULL,NULL)")?;
    ledger.0.execute(
        "INSERT INTO checkout_assignments VALUES(zeroblob(16),?,x'01',x'02',100,NULL)",
        [id],
    )?;
    assert!(ledger.cache_origin(&pins, 110).is_err());
    ledger
        .0
        .execute("UPDATE checkout_assignments SET released=120", [])?;
    drop(ledger);
    let ledger = Ledger::open(tmp.path())?;
    assert_eq!(ledger.cache_origin(&pins, 90)?, None);
    assert_eq!(
        ledger.cache_origin(&pins, 110)?,
        Some(("0".repeat(32), 12, 120))
    );
    assert_eq!(ledger.cache_origin(&pins, 130)?, None);
    ledger.0.execute("UPDATE turns SET lease=13", [])?;
    assert!(ledger.cache_origin(&pins, 110).is_err());
    ledger.0.execute("UPDATE turns SET lease=0", [])?;
    assert!(ledger.cache_origin(&pins, 110).is_err());
    assert!(Ledger::require_idle(tmp.path(), &pins).is_err());
    Ok(())
}
