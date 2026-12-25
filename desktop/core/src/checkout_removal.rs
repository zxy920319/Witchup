//! Permanent removal is a separate, one-shot operation. No recursive unlink,
//! shell, Git hooks, pruning or branch edits. Recovery only observes.
use super::*;
use crate::refresh::{Stamp, stamp};

struct Entry {
    path: PathBuf,
    version: Stamp,
    directory: bool,
}

fn inventory(
    path: &Path,
    admin: Option<&Path>,
    entries: &mut Vec<Entry>,
    depth: usize,
) -> Result<()> {
    if depth > 64 || entries.len() >= 100_000 {
        return Err("checkout limit".into());
    }
    let directory = fs::symlink_metadata(path)?.is_dir();
    let f = open(path, directory)?;
    if f.metadata()?.file_attributes() & (UNSAFE | FILE_ATTRIBUTE_READONLY) != 0
        || (!directory && links(&f)? != 1)
    {
        return Err("unsafe entry".into());
    }
    if let Err(err) = crate::file_checks::single_stream(path) {
        if !directory
            || err
                .downcast_ref::<io::Error>()
                .and_then(io::Error::raw_os_error)
                != Some(38)
        {
            return Err(err);
        }
    }
    if let Some(base) = admin {
        let rel = path.strip_prefix(base)?.to_str().ok_or("admin name")?;
        if !matches!(
            (rel, directory),
            ("", true)
                | ("logs" | "refs", true)
                | (
                    "logs\\HEAD"
                        | "HEAD"
                        | "ORIG_HEAD"
                        | "gitdir"
                        | "commondir"
                        | "index"
                        | "COMMIT_EDITMSG",
                    false
                )
        ) {
            return Err(format!("extra Git metadata {rel}").into());
        }
    }
    let version = stamp(&f).ok_or("file identity unavailable")?;
    if directory {
        for child in fs::read_dir(path)? {
            inventory(&child?.path(), admin, entries, depth + 1)?;
        }
    }
    entries.push(Entry {
        path: path.to_owned(),
        version,
        directory,
    });
    Ok(())
}

impl Entry {
    fn pin(self) -> Result<File> {
        let f = File::options()
            .access_mode(FILE_GENERIC_READ | DELETE)
            .share_mode(0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
            .open(&self.path)
            .map_err(|e| format!("busy {:?}: {e}", self.path.file_name()))?;
        if stamp(&f).as_ref() != Some(&self.version) || f.metadata()?.is_dir() != self.directory {
            return Err("checkout changed".into());
        }
        Ok(f)
    }
}

fn database(state: &Path) -> Result<rusqlite::Connection> {
    let db = control(state)?;
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS created_checkout(
        root BLOB PRIMARY KEY NOT NULL, locator BLOB NOT NULL);
        CREATE TABLE IF NOT EXISTS checkout_removal(
        execution BLOB PRIMARY KEY NOT NULL, root BLOB UNIQUE NOT NULL, scope BLOB NOT NULL,
        automatic INTEGER NOT NULL DEFAULT 0, generation INTEGER NOT NULL DEFAULT 0,
        phase TEXT NOT NULL DEFAULT 'ready');",
    )?;
    Ok(db)
}

#[derive(serde::Serialize, serde::Deserialize, PartialEq, Eq)]
struct Scope {
    tree: PathBuf,
    main: PathBuf,
    admin: PathBuf,
    branch: String,
    target: String,
    main_id: [u8; 32],
    admin_id: [u8; 32],
    ticket: String,
}
// This constructor stays private to permanent removal. Generic selections
// and directory scans still reject the private .wumode ancestor.
fn selection(tree: &Path, main: &Path) -> Result<Selection> {
    let parent = main.join(".wumode").join("worktrees");
    let legacy_parent = main.join(".witchup").join("worktrees");
    if tree.parent() != Some(parent.as_path()) && tree.parent() != Some(legacy_parent.as_path()) {
        return Selection::finished(tree, true);
    }
    let name = tree
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("invalid task")?;
    let suffix = name.strip_prefix("task-").ok_or("unknown creator")?;
    if suffix.len() != 32
        || !suffix.bytes().all(|c| c.is_ascii_hexdigit())
        || cleanup::blocked(main)
    {
        return Err("unsupported task".into());
    }
    let pins = local_directory(tree)?;
    let root = tree.canonicalize()?;
    let main_root = main.canonicalize()?;
    if root != main_root.join(".wumode").join("worktrees").join(name)
        && root != main_root.join(".witchup").join("worktrees").join(name)
    {
        return Err("redirected task".into());
    }
    Ok(Selection {
        root,
        _pins: pins,
        store: None,
    })
}

fn creation_key(root: [u8; 32]) -> [u8; 32] {
    Sha256::new()
        .chain_update(b"checkout-creation-v1")
        .chain_update(root)
        .finalize()
        .into()
}
impl Scope {
    fn verify_origin(&self, state: &Path, root: [u8; 32]) -> Result<()> {
        if !self.tree.starts_with(&self.main) {
            return Ok(());
        }
        let bytes: Vec<u8> = database(state)?.query_row(
            "SELECT locator FROM created_checkout WHERE root=?",
            [root],
            |r| r.get(0),
        )?;
        let mut created: Scope = serde_json::from_slice(&crate::coordinator::local_data(
            creation_key(root),
            &bytes,
            false,
        )?)?;
        if !created.ticket.is_empty() {
            return Err("invalid creation".into());
        }
        created.ticket.clone_from(&self.ticket);
        if &created != self {
            return Err("creation mismatch".into());
        }
        Ok(())
    }

    fn inspect(tree: &Path, main: &Path, ticket: String) -> Result<Self> {
        let a = selection(tree, main)?;
        let b = Selection::finished(main, true)?;
        let tree = a.root;
        let main = b.root;
        if main.starts_with(&tree) {
            return Err("unsupported location".into());
        }
        let admin = git_dir(&tree, &main)?;
        let _pins = local_directory(&admin)?;
        let branch = |dir: &Path| -> Result<String> {
            Ok(branch_path(&main, dir)?
                .strip_prefix(main.join(".git/refs/heads"))?
                .to_str()
                .ok_or("branch")?
                .replace('\\', "/"))
        };
        Ok(Self {
            branch: branch(&admin)?,
            target: branch(&main.join(".git"))?,
            main_id: checkout_identity(&open(&main, true)?)?,
            admin_id: checkout_identity(&open(&admin, true)?)?,
            tree,
            main,
            admin,
            ticket,
        })
    }
}

/// Created by the trusted local coordinator. Never accept paths or ownership
/// assertions from web content. Store only an encrypted locator in the ledger.
pub struct CheckoutRemoval {
    execution: [u8; 16],
    root: [u8; 32],
    scope: Scope,
    generation: i64,
    automatic: bool,
    phase: String,
}
impl CheckoutRemoval {
    // Called only after TaskTree created a fresh random branch and verified Git.
    pub(crate) fn created(state: &Path, tree: &Path, main: &Path, root: [u8; 32]) -> Result<()> {
        let scope = Scope::inspect(tree, main, String::new())?;
        let name = tree.file_name().and_then(|n| n.to_str()).ok_or("task")?;
        if scope.tree.parent() != Some(scope.main.join(".wumode").join("worktrees").as_path())
            && scope.tree.parent() != Some(scope.main.join(".witchup").join("worktrees").as_path())
            || scope.branch != format!("codex/{name}")
            || checkout_identity(&open(tree, true)?)? != root
        {
            return Err("unbound creation".into());
        }
        let bytes =
            crate::coordinator::local_data(creation_key(root), &serde_json::to_vec(&scope)?, true)?;
        database(state)?.execute(
            "INSERT INTO created_checkout(root,locator) VALUES(?,?)",
            params![root, bytes],
        )?;
        Ok(())
    }

    pub(crate) fn register(
        state: &Path,
        execution: [u8; 16],
        tree: &Path,
        main: &Path,
        ticket: &str,
    ) -> Result<()> {
        let scope = Scope::inspect(tree, main, ticket.into())?;
        let root = checkout_identity(&open(&scope.tree, true)?)?;
        scope.verify_origin(state, root)?;
        let db = database(state)?;
        let data = crate::coordinator::local_data(root, &serde_json::to_vec(&scope)?, true)?;
        if db.execute("INSERT INTO checkout_removal(execution,root,scope)
            SELECT execution,root,?3 FROM checkout_assignments WHERE execution=?1 AND root=?2 AND released IS NULL",
            params![execution,root,data])?!=1 {return Err("no active assignment".into())}
        Ok(())
    }
    /// Only opted-in execution identifiers are visible to the fallback timer.
    pub fn pending(state: &Path) -> Result<Vec<[u8; 16]>> {
        let db = database(state)?;
        let mut stmt = db.prepare(
            "SELECT execution FROM checkout_removal WHERE automatic=1 AND phase='ready'",
        )?;
        Ok(stmt
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?)
    }
    pub fn for_execution(state: &Path, execution: [u8; 16]) -> Result<Option<Self>> {
        let db = database(state)?;
        if !db.query_row(
            "SELECT EXISTS(SELECT 1 FROM checkout_removal WHERE execution=?)",
            [execution],
            |r| r.get::<_, bool>(0),
        )? {
            return Ok(None);
        }
        Self::load(state, execution).map(Some)
    }
    pub fn key(&self) -> String {
        format!("{}:{}", uuid(self.execution), self.generation)
    }
    pub(super) fn load(state: &Path, execution: [u8; 16]) -> Result<Self> {
        let db = database(state)?;
        let (root,data,generation,automatic,phase):([u8;32],Vec<u8>,i64,bool,String)=db.query_row(
            "SELECT root,scope,generation,automatic,phase FROM checkout_removal WHERE execution=?",[execution],
            |r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?)))?;
        let scope = serde_json::from_slice(&crate::coordinator::local_data(root, &data, false)?)?;
        let mut job = Self {
            execution,
            root,
            scope,
            generation,
            automatic,
            phase,
        };
        if job.phase == "deleting" && absent(&job.scope.tree) && absent(&job.scope.admin) {
            job.record_removed(state)?;
            job.phase = "removed".into();
        }
        if job.phase == "ready" && job.scope.verify_origin(state, root).is_err() {
            job.phase = "protected".into();
        }
        Ok(job)
    }
    pub fn automatic(&self) -> bool {
        self.automatic
    }
    fn current_delivery(&self, pin: [u8; 32], live: &dyn Fn() -> bool) -> Result<RemoteEvidence> {
        let key = self.ticket();
        let pr = PullRequest::parse(&PullRequest::discover(key, live)?)?;
        let remote = pr.hub_delivery(pin, key, live)?;
        let binding = remote.binding.as_ref().ok_or("missing binding")?;
        crate::tools::proposal::evidence::require_done(
            key,
            (
                &binding.ticket,
                &binding.execution,
                &binding.snapshot,
                &binding.digest,
            ),
            &remote.source,
            &remote.target,
            live,
        )?;
        Ok(remote)
    }
    pub fn ticket(&self) -> &str {
        &self.scope.ticket
    }
    pub fn description(&self) -> String {
        format!(
            "{}\n{} → {}\n永久删除本次工作树和 Git 登记。保留主仓库、分支及交付证据。",
            self.scope.tree.display(),
            self.scope.branch,
            self.scope.target
        )
    }
    pub fn choose(
        &self,
        state: &Path,
        enable: bool,
        confirm: impl FnOnce(&str) -> bool,
    ) -> Result<bool> {
        if enable && self.status() != "ready" {
            return Err("protected".into());
        }
        if enable {
            let scope = &self.scope;
            scope.verify_origin(state, self.root)?;
            if Scope::inspect(&scope.tree, &scope.main, scope.ticket.clone())? != *scope
                || checkout_identity(&open(&scope.tree, true)?)? != self.root
                || Ledger::open(state)?.released_owner(self.root)?.execution != self.execution
            {
                return Err("assignment changed".into());
            }
        }
        if enable && !confirm(&self.description()) {
            return Ok(false);
        }
        if database(state)?.execute("UPDATE checkout_removal SET automatic=?,generation=generation+1 WHERE execution=? AND generation=? AND phase='ready'",
            params![enable,self.execution,self.generation])?!=1 {return Err("selection changed".into())}
        Ok(true)
    }
    pub fn status(&self) -> &str {
        if self.phase == "ready"
            && !self.scope.tree.starts_with(&self.scope.main)
            && cleanup::blocked(&self.scope.tree)
        {
            return "protected";
        }
        &self.phase
    }

    /// Re-query authenticated completion. Never accept evidence from IPC.
    pub fn finish(
        &self,
        state: &Path,
        image: &Image,
        manual: bool,
        live: &dyn Fn() -> bool,
        pin: [u8; 32],
        confirm: impl FnOnce(&str) -> bool,
    ) -> Result<bool> {
        self.verify_and_remove(
            state,
            image,
            manual,
            live,
            || self.current_delivery(pin, live),
            confirm,
        )
    }
    pub(super) fn verify_and_remove(
        &self,
        state: &Path,
        image: &Image,
        manual: bool,
        live: &dyn Fn() -> bool,
        query: impl Fn() -> Result<RemoteEvidence>,
        confirm: impl FnOnce(&str) -> bool,
    ) -> Result<bool> {
        if self.status() != "ready" || (!manual && !self.automatic) || !live() {
            return Ok(false);
        }
        let s = &self.scope;
        let remote = query()?;
        if remote.hub_ticket.as_deref() != Some(self.ticket())
            || remote.source != s.branch
            || remote.target != s.target
        {
            return Err("delivery changed".into());
        }
        let prepare = || -> Result<TreeHold<'_>> {
            if Scope::inspect(&s.tree, &s.main, s.ticket.clone())? != *s {
                return Err("target changed".into());
            }
            s.verify_origin(state, self.root)?;
            let plan = TreeHold::prepare_inner(
                selection(&s.tree, &s.main)?,
                Selection::finished(&s.main, true)?,
                state,
                image,
                Some(&remote),
                live,
                s.tree.starts_with(&s.main),
            )?;
            if plan.recovery || plan.execution != Some(self.execution) || plan.root != self.root {
                return Err("assignment changed".into());
            }
            Ok(plan)
        };
        let first = prepare()?;
        let expected = (first.before.seal, first.before.target.clone());
        drop(first);
        if manual && !confirm(&self.description()) {
            return Ok(false);
        }
        if !live() {
            return Err("cancelled or shared".into());
        }
        let mut plan = prepare()?;
        if plan.before.seal != expected.0 || plan.before.target != expected.1 {
            return Err("preview expired".into());
        }
        let mut entries = Vec::new();
        inventory(&s.tree, None, &mut entries, 0)?;
        inventory(&s.admin, Some(&s.admin), &mut entries, 0)?;
        let mut fence = plan.before.fence;
        fence.release_tree(&s.tree)?;
        fence.release_tree(&s.admin)?;
        // Keep the main repository and branch tips pinned. Release only directory
        // handles that would conflict with DELETE access on the two roots.
        plan.selected._pins.pop();
        let admin_id = s.admin_id;
        plan.before
            ._pins
            .retain(|f| checkout_identity(f).ok() != Some(admin_id));
        let handles = entries
            .into_iter()
            .map(Entry::pin)
            .collect::<Result<Vec<_>>>()?;
        if !live() || !remote.same_delivery(&query()?) || !live() {
            return Err("completion changed".into());
        }
        s.verify_origin(state, self.root)?;
        let mut db = database(state)?;
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if !fence.unchanged() || tx.execute(
            "UPDATE checkout_removal SET phase='deleting',automatic=0 WHERE execution=?1 AND generation=?2
            AND phase='ready' AND (automatic=1 OR ?3) AND root=?4
            AND NOT EXISTS(SELECT 1 FROM tree_holds WHERE root=?4)
            AND (SELECT count(*) FROM checkout_assignments WHERE root=?4)=1
            AND EXISTS(SELECT 1 FROM checkout_assignments WHERE root=?4 AND execution=?1 AND released IS NOT NULL)",
            params![self.execution,self.generation,manual,self.root])?!=1 {return Err("cancelled or shared".into())}
        tx.execute(
            "INSERT INTO tree_holds(root,seal,token,phase) VALUES(?,?,?,'deleting')",
            params![self.root, expected.0, plan.token],
        )?;
        tx.commit()?;
        #[cfg(test)]
        interrupt(7)?;
        for handle in handles {
            delete_pinned(handle)?;
        }
        if !absent(&s.tree) || !absent(&s.admin) {
            return Err("verify removal".into());
        }
        #[cfg(test)]
        interrupt(8)?;
        self.record_removed(state)?;
        Ok(true)
    }
    fn record_removed(&self, state: &Path) -> Result<()> {
        let mut db = database(state)?;
        let tx = db.transaction()?;
        tx.execute(
            "UPDATE checkout_removal SET phase='removed' WHERE execution=?",
            [self.execution],
        )?;
        tx.execute(
            "DELETE FROM tree_holds WHERE root=? AND phase='deleting'",
            [self.root],
        )?;
        tx.commit()?;
        Ok(())
    }
}

impl TreeHold<'_> {
    pub fn delete_manual(self, live: &dyn Fn() -> bool) -> Result<()> {
        if self.recovery || self.execution.is_some() || !live() {
            return Err("invalid removal".into());
        }
        cleanup::audited(self.state, "checkout".into(), "tree_delete", || {
            let mut plan = self;
            let tree = plan.selected.root.clone();
            let admin = plan.before.admin.clone();
            let admin_id = checkout_identity(&open(&admin, true)?)?;
            let mut entries = Vec::new();
            inventory(&tree, None, &mut entries, 0)?;
            inventory(&admin, Some(&admin), &mut entries, 0)?;
            let mut fence = plan.before.fence;
            fence.release_tree(&tree)?;
            fence.release_tree(&admin)?;
            // Keep the main repository and branch tips pinned. Release only directory
            // handles that would conflict with DELETE access on the two roots.
            plan.selected._pins.pop();

            plan.before
                ._pins
                .retain(|f| checkout_identity(f).ok() != Some(admin_id));
            let handles = entries
                .into_iter()
                .map(Entry::pin)
                .collect::<Result<Vec<_>>>()?;

            let mut db = control(plan.state)?;
            let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            if !live() || !fence.unchanged() || tx.query_row("SELECT EXISTS(SELECT 1 FROM checkout_assignments WHERE root=?1 UNION ALL SELECT 1 FROM tree_holds WHERE root=?1)",[plan.root],|r|r.get::<_,bool>(0))? {return Err("changed".into())}
            for handle in handles {
                delete_pinned(handle)?;
            }
            if !absent(&tree) || !absent(&admin) {
                return Err("verify removal".into());
            }
            tx.commit()?;
            Ok(())
        })
    }
}
