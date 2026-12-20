//! Durable, single-turn state machine. Local trusted callers only.
//! No command strings, raw model output, external session IDs or prompts.
mod answers;
#[cfg(test)]
mod competing;
#[cfg(test)]
mod withdrawal;
pub(crate) use answers::local_data;
mod checkout;
use crate::{Result, store::control};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use std::path::Path;
use witchup_file_worker::Launch;

/// Opaque IDs resolved by the host. The request digest covers the scoped
/// input, project, operation, grant and baseline, never a caller-supplied hash.
#[derive(Clone, Copy)]
pub struct Intent {
    pub device: [u8; 16],
    pub request: [u8; 16],
    pub execution: [u8; 16],
    pub snapshot: [u8; 16],
    pub workspace: [u8; 32],
    pub digest: [u8; 32],
    pub lease: i64,
    pub expires: i64,
}
#[derive(Debug, PartialEq)]
pub enum Admission {
    New,
    Existing(String),
    Wait,
}
#[derive(Clone, Copy)]
pub enum Event {
    Approved,
    Result,
    Exited,
    Applied,
    Diff,
    Build,
    Unit,
    Integration,
    Acceptance,
    Commit,
    PullRequest,
    Merged,
    Confirmed,
    Cancelled,
    Unknown,
}
impl Event {
    fn step(self) -> (&'static str, &'static str, &'static str) {
        use Event::*;
        match self {
            Approved => ("intent", "approved", "approved"),
            Result => ("started", "result", "result"),
            Exited => ("result", "exit_ok", "proposed"),
            Applied => ("applying", "verified_change", "applied"),
            Diff => ("applied", "diff", "diff"),
            Build => ("diff", "build", "build"),
            Unit => ("build", "unit", "unit"),
            Integration => ("unit", "integration", "tested"),
            Acceptance => ("tested", "acceptance", "accepted"),
            Commit => ("accepted", "commit", "committed"),
            PullRequest => ("committed", "pr", "review"),
            Merged => ("review", "merged", "merged"),
            Confirmed => ("merged", "hub_confirmed", "complete"),
            Cancelled => ("started", "stopped", "cancelled"),
            Unknown => ("started", "uncertain", "unknown"),
        }
    }
}
pub struct Ledger(Connection);
/// Produced by the host from the selected repository and pinned file.
/// Only opaque digests/identities cross this boundary.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Baseline {
    pub workspace: [u8; 32],
    pub branch: [u8; 32],
    pub remote: [u8; 32],
    pub head: [u8; 32],
    pub file: [u8; 32],
    pub contents: [u8; 32],
}
impl Baseline {
    pub(crate) fn commitment(self, proposal: [u8; 32]) -> Result<[u8; 32]> {
        use sha2::{Digest, Sha256};
        let mut h = Sha256::new();
        for field in [
            self.workspace,
            self.branch,
            self.remote,
            self.head,
            self.file,
            self.contents,
            proposal,
        ] {
            if field == [0; 32] {
                return Err("missing baseline".into());
            }
            h.update(field);
        }
        Ok(h.finalize().into())
    }
    pub fn fingerprint(self) -> [u8; 32] {
        use sha2::{Digest, Sha256};
        let mut h = Sha256::new();
        for field in [
            self.workspace,
            self.branch,
            self.remote,
            self.head,
            self.file,
            self.contents,
        ] {
            h.update(field)
        }
        h.finalize().into()
    }
}
#[derive(Debug, PartialEq, Eq, serde::Serialize)]
pub enum Check {
    NotRun,
    Passed,
}
#[derive(Debug, PartialEq, Eq, serde::Serialize)]
pub struct Checks {
    pub diff: Check,
    pub build: Check,
    pub unit: Check,
    pub integration: Check,
}
impl Ledger {
    pub fn open(dir: &Path) -> Result<Self> {
        let c = control(dir)?;
        c.execute_batch(
            "CREATE TABLE IF NOT EXISTS turns(
        device BLOB NOT NULL,request BLOB NOT NULL,execution BLOB PRIMARY KEY NOT NULL,
        snapshot BLOB NOT NULL,workspace BLOB NOT NULL,digest BLOB NOT NULL,
        lease INTEGER NOT NULL,expires INTEGER NOT NULL,phase TEXT NOT NULL,
        pid INTEGER,birth INTEGER,UNIQUE(device,request));
        CREATE TABLE IF NOT EXISTS local_answers(
 execution BLOB PRIMARY KEY NOT NULL REFERENCES turns(execution),
 session_tag BLOB CHECK(session_tag IS NULL OR length(session_tag)=32),
 answer INTEGER NOT NULL CHECK(answer BETWEEN 0 AND 255));
        CREATE TABLE IF NOT EXISTS final_text(
 execution BLOB PRIMARY KEY NOT NULL REFERENCES turns(execution),
 session_tag BLOB NOT NULL CHECK(length(session_tag)=32),
 sealed BLOB NOT NULL CHECK(length(sealed) BETWEEN 1 AND 131072));
        CREATE TABLE IF NOT EXISTS desktop_requests(
        execution BLOB PRIMARY KEY NOT NULL REFERENCES turns(execution),
        frame BLOB NOT NULL CHECK(length(frame) BETWEEN 1 AND 4096));
        CREATE UNIQUE INDEX IF NOT EXISTS one_writer ON turns(workspace)
        WHERE phase NOT IN ('cancelled','complete');
        CREATE TABLE IF NOT EXISTS turn_events(
        seq INTEGER PRIMARY KEY AUTOINCREMENT,execution BLOB NOT NULL,
        kind TEXT NOT NULL,proof BLOB,ack INTEGER NOT NULL DEFAULT 0,
        at INTEGER DEFAULT(unixepoch()),UNIQUE(execution,kind));",
        )?;
        Self::checkout_schema(&c)?;
        Ok(Self(c))
    }
    // Only the validated, typed result reaches storage. Publish the result,
    // successful exit and both receipts together, never a partial answer.
    pub(crate) fn save_answer(
        &mut self,
        k: &Intent,
        tag: Option<[u8; 32]>,
        answer: u8,
        live: impl Fn() -> bool,
    ) -> Result<()> {
        use sha2::{Digest, Sha256};
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !live()||tx.execute("UPDATE turns SET phase='proposed' WHERE execution=? AND device=? AND request=? AND snapshot=? AND workspace=? AND digest=? AND lease=? AND expires=? AND expires>unixepoch() AND phase='started'",params![k.execution,k.device,k.request,k.snapshot,k.workspace,k.digest,k.lease,k.expires])?!=1{return Err("expired or changed".into())}
        tx.execute(
            "INSERT INTO local_answers VALUES(?,?,?)",
            params![k.execution, tag, answer],
        )?;
        let proof = answer_proof(k, tag, answer);
        let exit: [u8; 32] = Sha256::digest(0u32.to_le_bytes()).into();
        tx.execute("INSERT INTO turn_events(execution,kind,proof) VALUES(?1,'result',?2),(?1,'exit_ok',?3)",params![k.execution,proof,exit])?;
        if !live() {
            return Err("withdrawn".into());
        }
        tx.commit()?;
        Ok(())
    }
    pub(crate) fn answer(&self, k: &Intent) -> Result<Option<(bool, u8)>> {
        if self.existing(k)?.as_deref() != Some("proposed") {
            return Ok(None);
        }
        let (tag,value,proof):(Option<[u8;32]>,u8,[u8;32])=self.0.query_row("SELECT session_tag,answer,proof FROM local_answers JOIN turn_events USING(execution) WHERE execution=? AND kind='result'",[k.execution],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
        if proof != answer_proof(k, tag, value) {
            return Err("changed result".into());
        }
        Ok(Some((tag.is_some(), value)))
    }
    pub(crate) fn has_execution(&self, id: [u8; 16]) -> Result<bool> {
        Ok(self.0.query_row(
            "SELECT EXISTS(SELECT 1 FROM turns WHERE execution=?)",
            [id],
            |r| r.get(0),
        )?)
    }
    pub(crate) fn existing(&self, k: &Intent) -> Result<Option<String>> {
        let row=self.0.query_row("SELECT phase,execution=?3 AND snapshot=?4 AND workspace=?5 AND digest=?6 AND lease=?7 AND expires=?8 FROM turns WHERE device=?1 AND request=?2",params![k.device,k.request,k.execution,k.snapshot,k.workspace,k.digest,k.lease,k.expires],|r|Ok((r.get::<_,String>(0)?,r.get::<_,bool>(1)?))).optional()?;
        match row {
            Some((s, true)) => Ok(Some(s)),
            Some(_) => Err("conflicting request".into()),
            None => Ok(None),
        }
    }
    pub fn admit(
        &mut self,
        k: &Intent,
        dependencies_ready: bool,
        granted: impl Fn() -> bool,
    ) -> Result<Admission> {
        self.admit_bound(k, dependencies_ready, granted, None)
    }
    pub(crate) fn history_snapshot(&self) -> Result<rusqlite::Transaction<'_>> {
        Ok(self.0.unchecked_transaction()?)
    }
    pub(crate) fn timeline(&self, execution: [u8; 16]) -> Result<Vec<(String, i64, bool)>> {
        let mut stmt = self.0.prepare(
            "SELECT kind,at,ack FROM turn_events WHERE execution=? ORDER BY seq LIMIT 32",
        )?;
        let events: Vec<(String, i64, bool)> = stmt
            .query_map([execution], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        if events.is_empty()
            || events.len() == 32
            || events.iter().any(|e| {
                !matches!(
                    e.0.as_str(),
                    "intent"
                        | "approved"
                        | "launch"
                        | "result"
                        | "exit_ok"
                        | "apply_intent"
                        | "verified_change"
                        | "diff"
                        | "build"
                        | "unit"
                        | "integration"
                        | "acceptance"
                        | "commit"
                        | "pr"
                        | "merged"
                        | "hub_confirmed"
                        | "stopped"
                        | "uncertain"
                )
            })
        {
            return Err("unrecognized receipts".into());
        }
        Ok(events)
    }
    pub(crate) fn recent_desktop(&self) -> Result<Vec<([u8; 16], i64)>> {
        let mut stmt=self.0.prepare("SELECT execution,at FROM turn_events JOIN desktop_requests USING(execution) WHERE kind='intent' ORDER BY seq DESC LIMIT 100")?;
        Ok(stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?)
    }
    // Never use a renderer-supplied ticket or pick the latest of several matches.
    pub(crate) fn delivery_candidate(
        &self,
        commit: [u8; 32],
        pr: [u8; 32],
    ) -> Result<Option<crate::delegation::Target>> {
        let _read = self.history_snapshot()?;
        let mut stmt=self.0.prepare("SELECT t.execution FROM turns t
            JOIN turn_events c ON c.execution=t.execution AND c.kind='commit' AND c.proof=?1
            JOIN turn_events p ON p.execution=t.execution AND p.kind='pr' AND p.proof=?2 AND p.seq>c.seq
            JOIN desktop_requests d ON d.execution=t.execution
            WHERE t.phase IN ('review','merged','complete') LIMIT 2")?;
        let ids = stmt
            .query_map(params![commit, pr], |r| r.get::<_, [u8; 16]>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let [id] = ids.as_slice() else {
            return Ok(None);
        };
        let req = crate::delegation::Request::parse(&self.desktop_frame(*id)?)?;
        let k = req.intent()?;
        let target = req.grant.offer.target;
        if k.execution != *id
            || !target.valid()
            || self.existing(&k)?.is_none()
            || req.grant.offer.capability != crate::delegation::Capability::CodexFilterChange
        {
            return Err("unbound change".into());
        }
        // A PR locator cannot replace the original approval, exit, change
        // and test chain. Require an acknowledged, released assignment for
        // this exact baseline, even if a stale phase says "review".
        let registered:bool=self.0.query_row(
            "SELECT EXISTS(SELECT 1 FROM checkout_assignments a
             JOIN turn_events i ON i.execution=a.execution AND i.kind='apply_intent'
             WHERE a.execution=?1 AND a.binding=?2 AND a.proof=i.proof
             AND a.released IS NOT NULL AND length(a.root)=32 AND a.root!=zeroblob(32)
             AND NOT EXISTS(SELECT 1 FROM turn_events e WHERE e.execution=a.execution
             AND e.seq<=(SELECT seq FROM turn_events WHERE execution=a.execution AND kind='verified_change')
             AND e.ack IS NOT 1))",
            params![id,req.baseline],|r|r.get(0))?;
        if !registered || self.checks(&k)?.integration != Check::Passed {
            return Err("unverified local delivery".into());
        }
        Ok(Some(target))
    }
    pub(crate) fn desktop_frame(&self, execution: [u8; 16]) -> Result<Vec<u8>> {
        Ok(self.0.query_row(
            "SELECT frame FROM desktop_requests WHERE execution=? AND length(frame) BETWEEN 1 AND 4096",
            [execution], |row| row.get(0),
        )?)
    }
    pub(crate) fn admit_bound(
        &mut self,
        k: &Intent,
        dependencies_ready: bool,
        granted: impl Fn() -> bool,
        frame: Option<&[u8]>,
    ) -> Result<Admission> {
        if !granted()
            || k.lease <= 0
            || [k.device, k.request, k.snapshot, k.execution].contains(&[0; 16])
            || k.workspace == [0; 32]
            || k.digest == [0; 32]
        {
            return Err("invalid or revoked".into());
        }
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if let Some((phase,same))=tx.query_row("SELECT phase,execution=?3 AND snapshot=?4 AND workspace=?5 AND digest=?6 AND lease=?7 AND expires=?8 FROM turns WHERE device=?1 AND request=?2",params![k.device,k.request,k.execution,k.snapshot,k.workspace,k.digest,k.lease,k.expires],|r|Ok((r.get::<_,String>(0)?,r.get::<_,bool>(1)?))).optional()?{
            if !same||!granted(){return Err("conflicting request".into())}
            return Ok(Admission::Existing(phase))
        }
        if !dependencies_ready||tx.query_row("SELECT EXISTS(SELECT 1 FROM turns WHERE workspace=? AND phase NOT IN ('cancelled','complete'))",[k.workspace],|r|r.get::<_,bool>(0))?{return Ok(Admission::Wait)}
        if tx.execute("INSERT INTO turns(device,request,execution,snapshot,workspace,digest,lease,expires,phase) SELECT ?1,?2,?3,?4,?5,?6,?7,?8,'intent' WHERE ?8>unixepoch()",params![k.device,k.request,k.execution,k.snapshot,k.workspace,k.digest,k.lease,k.expires])?!=1{return Err("expired".into())}
        tx.execute(
            "INSERT INTO turn_events(execution,kind) VALUES(?,'intent')",
            [k.execution],
        )?;
        if let Some(frame) = frame {
            tx.execute(
                "INSERT INTO desktop_requests(execution,frame) VALUES(?,?)",
                params![k.execution, frame],
            )?;
        }
        if !granted() {
            return Err("revoked".into());
        }
        tx.commit()?;
        Ok(Admission::New)
    }
    fn advance(
        &mut self,
        k: &Intent,
        step: (&str, &str, &str),
        proof: [u8; 32],
        child: Option<Launch>,
        live: impl Fn() -> bool,
    ) -> Result<()> {
        if !live() || proof == [0; 32] {
            return Err("unverified".into());
        }
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (before, event, after) = step;
        if event=="verified_change" && !tx.query_row("SELECT EXISTS(SELECT 1 FROM turn_events WHERE execution=? AND kind='result' AND proof=?)",params![k.execution,proof],|r|r.get::<_,bool>(0))?{
 return Err("unreviewed postimage".into())
 }
        let (pid, birth) = child.map_or((None, None), |c| (Some(c.pid), Some(c.created)));
        let n=tx.execute("UPDATE turns SET phase=?,pid=coalesce(?,pid),birth=coalesce(?,birth)
        WHERE device=? AND request=? AND execution=? AND snapshot=? AND workspace=? AND digest=? AND lease=? AND expires=? AND expires>unixepoch() AND phase=?",
        params![after,pid,birth,k.device,k.request,k.execution,k.snapshot,k.workspace,k.digest,k.lease,k.expires,before])?;
        if n != 1 {
            return Err("stale or invalid transition".into());
        }
        tx.execute(
            "INSERT INTO turn_events(execution,kind,proof) VALUES(?,?,?)",
            params![k.execution, event, proof],
        )?;
        if !live() {
            return Err("revoked".into());
        }
        tx.commit()?;
        Ok(())
    }
    pub fn record(
        &mut self,
        k: &Intent,
        evt: Event,
        proof: [u8; 32],
        live: impl Fn() -> bool,
    ) -> Result<()> {
        self.advance(k, evt.step(), proof, None, live)
    }
    /// Only record an intent. The caller must retain the verified handle,
    /// recheck the grant and verify the actual effect before recording Applied.
    pub fn prepare_change(
        &mut self,
        k: &Intent,
        approved: Baseline,
        current: Baseline,
        proposal: [u8; 32],
        live: impl Fn() -> bool,
    ) -> Result<()> {
        if !live() || approved != current || k.workspace != current.workspace {
            return Err("baseline changed".into());
        }
        let proof = current.commitment(proposal)?;
        let matches:bool=self.0.query_row("SELECT count(*)=2 FROM turn_events WHERE execution=? AND ((kind='result' AND proof=?) OR (kind='approved' AND proof=?))",params![k.execution,proposal,approved.fingerprint()],|r|r.get(0))?;
        if !matches {
            return Err("proposal mismatch".into());
        }
        self.advance(
            k,
            ("proposed", "apply_intent", "applying"),
            proof,
            None,
            &live,
        )?;
        if !live() {
            return Err("revoked".into());
        }
        Ok(())
    }
    pub fn checks(&self, k: &Intent) -> Result<Checks> {
        use Event::*;
        let chain = [
            ("", "intent", "intent"),
            Approved.step(),
            ("approved", "launch", "started"),
            Result.step(),
            Exited.step(),
            ("proposed", "apply_intent", "applying"),
            Applied.step(),
            Diff.step(),
            Build.step(),
            Unit.step(),
            Integration.step(),
            Acceptance.step(),
            Commit.step(),
            PullRequest.step(),
            Merged.step(),
            Confirmed.step(),
        ];
        let mut stmt = self.0.prepare(
            "SELECT t.phase,e.kind,e.proof,t.pid,t.birth
             FROM turns t JOIN turn_events e USING(execution)
             WHERE t.device=? AND t.request=? AND t.execution=? AND t.snapshot=? AND t.lease=?
             AND t.workspace=? AND t.digest=? AND t.expires=? ORDER BY e.seq LIMIT 17",
        )?;
        let mut rows = stmt.query(params![
            k.device,
            k.request,
            k.execution,
            k.snapshot,
            k.lease,
            k.workspace,
            k.digest,
            k.expires
        ])?;
        let mut count = 0;
        let mut phase = String::new();
        let mut previous = "";
        let mut proposal = None;
        while let Some(row) = rows.next()? {
            let Some(&(before, kind, after)) = chain.get(count) else {
                return Err("extra receipts".into());
            };
            phase = row.get(0)?;
            let proof: Option<[u8; 32]> = row.get(2)?;
            if before != previous
                || row.get::<_, String>(1)? != kind
                || (kind == "intent") != proof.is_none()
                || proof == Some([0; 32])
                || (kind == "verified_change" && proposal != proof)
                || (kind == "launch" && (row.get::<_, u32>(3)? == 0 || row.get::<_, u64>(4)? == 0))
            {
                return Err("inconsistent receipt sequence".into());
            }
            if kind == "result" {
                proposal = proof;
            }
            previous = after;
            count += 1;
        }
        if count == 0 || previous != phase {
            return Err("receipt phase mismatch".into());
        }
        let flag = |event: Event| {
            if chain[..count].contains(&event.step()) {
                Check::Passed
            } else {
                Check::NotRun
            }
        };
        Ok(Checks {
            diff: flag(Diff),
            build: flag(Build),
            unit: flag(Unit),
            integration: flag(Integration),
        })
    }
    /// Run while the owned job is suspended. Veto must tear down the job.
    pub fn receipt(
        &mut self,
        k: &Intent,
        child: Launch,
        image: [u8; 32],
        live: impl Fn() -> bool,
    ) -> Result<()> {
        if child.pid == 0 || child.created == 0 {
            return Err("missing process identity".into());
        }
        self.advance(
            k,
            ("approved", "launch", "started"),
            image,
            Some(child),
            &live,
        )?;
        if !live() {
            return Err("revoked".into());
        }
        Ok(())
    }
    /// Never look up or stop an arbitrary PID. Compare with a retained job handle.
    pub fn owns(&self, k: &Intent, child: Launch) -> Result<bool> {
        Ok(self.0.query_row("SELECT EXISTS(SELECT 1 FROM turns WHERE device=? AND request=? AND execution=? AND snapshot=? AND workspace=? AND digest=? AND lease=? AND expires=? AND phase IN ('started','result') AND pid=? AND birth=?)",params![k.device,k.request,k.execution,k.snapshot,k.workspace,k.digest,k.lease,k.expires,child.pid,child.created],|r|r.get(0))?)
    }
    pub(crate) fn change_proof(&self, k: &Intent) -> Result<[u8; 32]> {
        Ok(self.0.query_row(
            "SELECT proof FROM turn_events WHERE execution=? AND kind='apply_intent'",
            [k.execution],
            |r| r.get(0),
        )?)
    }
    pub fn pending(&self, k: &Intent) -> Result<Vec<(i64, String)>> {
        let mut stmt=self.0.prepare("SELECT seq,kind FROM turn_events JOIN turns USING(execution) WHERE device=? AND request=? AND execution=? AND snapshot=? AND lease=? AND workspace=? AND digest=? AND expires=? AND ack=0 ORDER BY seq LIMIT 100")?;
        Ok(stmt
            .query_map(
                params![
                    k.device,
                    k.request,
                    k.execution,
                    k.snapshot,
                    k.lease,
                    k.workspace,
                    k.digest,
                    k.expires
                ],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?
            .collect::<rusqlite::Result<_>>()?)
    }
    pub(crate) fn uncertain(&self, k: &Intent, proof: [u8; 32]) -> Result<(i64, bool)> {
        if self.existing(k)?.as_deref() != Some("unknown") {
            return Err("no matching evidence".into());
        }
        Ok(self.0.query_row(
            "SELECT seq,ack FROM turn_events WHERE execution=? AND kind='uncertain' AND proof=?",
            params![k.execution, proof],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?)
    }
    /// Validate the queue head under the writer lock. A permit may be
    /// withdrawn while SQLite is waiting for a competing transaction.
    pub(crate) fn acknowledge_bound(
        &self,
        k: &Intent,
        seq: i64,
        verify_head: impl FnOnce() -> Result<()>,
        live: impl Fn() -> bool,
    ) -> Result<()> {
        if !live() {
            return Err("revoked".into());
        }
        let tx = rusqlite::Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        verify_head()?;
        self.acknowledge(k, seq)?;
        if !live() {
            return Err("revoked".into());
        }
        tx.commit()?;
        Ok(())
    }
    pub fn acknowledge(&self, k: &Intent, seq: i64) -> Result<()> {
        if self.0.execute("UPDATE turn_events SET ack=1 WHERE seq=? AND execution IN (SELECT execution FROM turns WHERE device=? AND request=? AND execution=? AND snapshot=? AND lease=? AND workspace=? AND digest=? AND expires=?)",params![seq,k.device,k.request,k.execution,k.snapshot,k.lease,k.workspace,k.digest,k.expires])?!=1{return Err("wrong event".into())}
        Ok(())
    }
    /// Called only on startup under the single-instance lock. Keep ownership
    /// reserved until a separate reconciliation accounts for real effects.
    pub(crate) fn interrupt_unfinished(&mut self) -> Result<()> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute("INSERT INTO turn_events(execution,kind) SELECT execution,'uncertain' FROM turns WHERE phase IN ('intent','approved','started','result','applying')",[])?;
        tx.execute("UPDATE turns SET phase='unknown' WHERE phase IN ('intent','approved','started','result','applying')",[])?;
        tx.commit()?;
        Ok(())
    }
}
fn answer_proof(k: &Intent, tag: Option<[u8; 32]>, value: u8) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(k.digest);
    h.update(k.execution);
    h.update([u8::from(tag.is_some()), value]);
    h.update(tag.unwrap_or_default());
    h.finalize().into()
}
