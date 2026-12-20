//! A lease assignment covers the host-verified checkout only. Ending the
//! assignment never authorizes deleting a tree, branch, cache or session.
use super::*;
use crate::delegation::{Capability, Request};

impl Ledger {
    pub(super) fn checkout_schema(db: &Connection) -> Result<()> {
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS checkout_assignments(
            execution BLOB PRIMARY KEY NOT NULL REFERENCES turns(execution),
            root BLOB NOT NULL, binding BLOB NOT NULL, proof BLOB NOT NULL,
            registered INTEGER NOT NULL DEFAULT(unixepoch()), released INTEGER);
            CREATE UNIQUE INDEX IF NOT EXISTS active_checkout ON checkout_assignments(root)
            WHERE released IS NULL;
CREATE TABLE IF NOT EXISTS tree_holds(
root BLOB PRIMARY KEY NOT NULL, seal BLOB NOT NULL, token TEXT UNIQUE NOT NULL,phase TEXT NOT NULL,marker BLOB);
CREATE TRIGGER IF NOT EXISTS parked_checkout BEFORE INSERT ON checkout_assignments
WHEN EXISTS(SELECT 1 FROM tree_holds WHERE root=NEW.root)
BEGIN SELECT RAISE(ABORT,'parked checkout'); END;",
        )?;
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
        let mut query = db.0.prepare(
            "SELECT EXISTS(SELECT 1 FROM checkout_assignments WHERE root=?1 AND released IS NULL) OR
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
