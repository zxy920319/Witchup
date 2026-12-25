//! Reversible whole-checkout hold. Git registration stays locked at the original
//! name while parked. No Git command, branch deletion or recursive deletion.
use super::*;
use crate::{coordinator::Ledger, refresh::Refresh, tools::proposal::uuid};
use std::io::{Read, Write};

#[path = "checkout_removal.rs"]
mod removal;
pub use removal::CheckoutRemoval;
#[path = "build_target.rs"]
mod build_target;
pub use build_target::BuildTarget;
struct Observation {
    seal: [u8; 32],
    admin: PathBuf,
    head: String,
    target: String,
    files: u64,
    bytes: u64,
    fence: Refresh,
    _pins: Vec<File>,
}
pub struct TreeHold<'a> {
    selected: Selection,
    repo: Selection,
    original: PathBuf,
    parked: PathBuf,
    state: &'a Path,
    image: &'a Image,
    root: [u8; 32],
    execution: Option<[u8; 16]>,
    token: String,
    recovery: bool,
    before: Observation,
}
struct Inspect<'a> {
    nested: bool,
    original: &'a Path,
    repo: &'a Path,
    state: &'a Path,
    image: &'a Image,
}
impl Selection {
    /// Diagnostic only. Always re-run the independent hold checks on apply.
    pub fn checkout_status(
        &self,
        main: &Selection,
        state: &Path,
        image: &Image,
        live: impl Fn() -> bool,
    ) -> Result<&'static str> {
        if !live() {
            return Err("revoked".into());
        }
        check_scope(state, &self.root, &main.root)?;
        let admin = git_dir(&self.root, &main.root)?;
        let _admin = local_directory(&admin)?;
        if self.root == main.root {
            marker_text(&admin.join("HEAD"))?;
            return Ok("main");
        }
        let current = marker_text(&admin.join("HEAD"))?;
        if current.len() == 40 && current.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Ok("detached");
        }
        let inspect = Inspect {
            nested: false,
            original: &self.root,
            repo: &main.root,
            state,
            image,
        };
        let result = inspect.preview(&self.root, None, &live);
        if !live() {
            return Err("revoked".into());
        }
        match result {
            Ok(observation) if observation.fence.unchanged() => Ok("clean"),
            Ok(_) => Ok("changed"),
            Err(e)
                if e.downcast_ref::<io::Error>()
                    .is_some_and(|e| matches!(e.raw_os_error(), Some(32 | 33))) =>
            {
                Ok("open")
            }
            Err(e) => match e.to_string().as_str() {
                "git locked" => Ok("locked"),
                "git busy" | "ref busy" => Ok("busy"),
                "modified file" | "staged changes" | "missing file" | "unexpected file type" => {
                    Ok("dirty")
                }
                "protected" | "untracked or ignored entry" => Ok("extra"),
                "unstable preview" | "tip changed" => Ok("changed"),
                _ => Err(e),
            },
        }
    }
}
fn marker(token: &str) -> String {
    format!("WuMode temporary hold {token}\n")
}
fn legacy_marker(token: &str) -> String {
    format!("Witchup temporary hold {token}\n")
}
fn lock_file(state: &Path, admin: &Path, token: &str) -> Result<File> {
    let path = admin.join("locked");
    let mut f = File::options()
        .access_mode(FILE_GENERIC_READ | DELETE)
        .share_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(&path)?;
    if f.metadata()?.file_attributes() & UNSAFE != 0
        || links(&f)? != 1
        || (f.metadata()?.len() != marker(token).len() as u64
            && f.metadata()?.len() != legacy_marker(token).len() as u64)
    {
        return Err("foreign lock".into());
    }
    crate::file_checks::single_stream(&path)?;
    let mut text = String::new();
    f.read_to_string(&mut text)?;
    let stored: [u8; 24] = control(state)?.query_row(
        "SELECT marker FROM tree_holds WHERE token=?",
        [token],
        |r| r.get(0),
    )?;
    if id(&f)? != stored || (text != marker(token) && text != legacy_marker(token)) {
        return Err("foreign lock".into());
    }
    Ok(f)
}
fn delete_pinned(f: File) -> Result<()> {
    let info = FILE_DISPOSITION_INFO { DeleteFile: true };
    if unsafe {
        SetFileInformationByHandle(
            f.as_raw_handle(),
            FileDispositionInfo,
            std::ptr::from_ref(&info).cast(),
            std::mem::size_of_val(&info) as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error().into());
    }
    Ok(())
}
impl Inspect<'_> {
    // A first read on Windows may itself update directory metadata.
    // Retry only before displaying any preview. Never accept a changed seal.
    fn preview(
        &self,
        path: &Path,
        lock: Option<&str>,
        live: &dyn Fn() -> bool,
    ) -> Result<Observation> {
        let first = self.observe(path, lock, live)?;
        if first.fence.unchanged() {
            return Ok(first);
        }
        let next = self.observe(path, lock, live)?;
        if first.seal != next.seal || first.target != next.target || !next.fence.unchanged() {
            return Err("unstable preview".into());
        }
        Ok(next)
    }
    fn observe(
        &self,
        path: &Path,
        lock: Option<&str>,
        live: &dyn Fn() -> bool,
    ) -> Result<Observation> {
        if !live() {
            return Err("revoked".into());
        }
        check_paths(self.state, path, self.repo, true)?;
        let main = self.repo;
        let admin = git_dir_at(path, self.original, main)?;
        let common = main.join(".git");
        let mut pins = local_directory(&admin)?;
        let mut fence = Refresh::new();
        let mut h = Sha256::new();
        for p in [self.original, main, &admin] {
            h.update(p.to_str().ok_or("path")?.as_bytes());
            h.update([0]);
        }
        let mut head = String::new();
        let mut target = String::new();
        for p in [&admin, &common] {
            fence.guard(p)?;
            for name in [
                "index.lock",
                "HEAD.lock",
                "config.lock",
                "MERGE_HEAD",
                "CHERRY_PICK_HEAD",
                "REVERT_HEAD",
                "rebase-apply",
                "rebase-merge",
                "sequencer",
                "modules",
                "BISECT_LOG",
            ] {
                if !absent(&p.join(name)) {
                    return Err("git busy".into());
                }
            }
            if p == &admin
                && let Some(token) = lock
            {
                drop(lock_file(self.state, p, token)?)
            } else if !absent(&p.join("locked")) {
                return Err("git locked".into());
            }
            let (mut ancestors, tip) = branch(main, p)?;
            pins.append(&mut ancestors);
            fence.guard(tip.parent().ok_or("branch")?)?;
            let file = open(&tip, false)?;
            if links(&file)? != 1 || file.metadata()?.len() > 64 {
                return Err("invalid tip".into());
            }
            let mut text = String::new();
            (&file).read_to_string(&mut text)?;
            let sha = text.trim_end().to_owned();
            if sha.len() != 40 || !sha.bytes().all(|c| c.is_ascii_hexdigit()) {
                return Err("unknown tip".into());
            }
            if p == &admin {
                head = sha.clone()
            } else {
                target = sha.clone()
            }
            h.update(tip.to_str().ok_or("branch")?);
            // The main branch may advance between parking and recovery.
            if p == &admin {
                h.update(&sha);
            }
            pins.push(file);
        }
        if !fence.unchanged() {
            return Err("tip changed".into());
        }
        let nested = self.nested;
        if nested {
            // A linked checkout must not also be payload of the main index.
            // Match that index to HEAD too, so staged removal cannot hide overlap.
            local_git::clean(main, &common, &target, live, true)?;
            pins.push(open(&common.join("index"), false)?);
        }
        let expected = local_git::clean(main, &admin, &head, live, nested)?;
        let mut probe = Probe {
            expected: None,
            worker: Worker::spawn(&self.image.path, self.image.digest, |_| Ok(()))?,
            store: SharedStore::default(),
            live,
            seq: 0,
            out: Snapshot::default(),
            fence: Some(&mut fence),
        };
        for name in ["gitdir", "commondir", "HEAD", "index"] {
            probe.walk(
                &admin.join(name),
                &Path::new(".git").join(name),
                false,
                true,
            )?;
        }
        probe.walk(&path.join(".git"), Path::new(".git"), false, true)?;
        for (relative, kind) in expected.iter().rev() {
            if kind.is_none() {
                let p = path.join(relative);
                let _pins = local_directory(&p)?;
                probe.fence.as_mut().ok_or("watch")?.guard(&p)?;
            }
        }
        probe.expected = Some(expected);
        probe.fence.as_mut().ok_or("watch")?.guard(path)?;
        for e in fs::read_dir(path)? {
            let e = e?;
            let name = e.file_name();
            if name == ".git" {
                continue;
            }
            if cleanup::blocked(Path::new(&name))
                && !(nested && (name == "desktop" || name == ".wumode" || name == ".witchup"))
            {
                return Err("protected".into());
            }
            probe.walk(&e.path(), Path::new(&name), false, true)?;
        }
        if !probe.expected.as_ref().is_some_and(|v| v.is_empty()) {
            return Err("missing file".into());
        }
        for (key, value) in &probe.out.files {
            h.update(key.to_str().ok_or("name")?);
            h.update([0]);
            h.update(value);
        }
        let files = probe.seq - 5;
        let bytes = probe.out.bytes;
        drop(probe);
        let root = checkout_identity(&open(path, true)?)?;
        h.update(root);
        if !live() {
            return Err("revoked".into());
        }
        Ok(Observation {
            seal: h.finalize().into(),
            admin,
            head,
            target,
            files,
            bytes,
            fence,
            _pins: pins,
        })
    }
}

impl<'a> TreeHold<'a> {
    /// Only a new, non-IPC Hub query can supply the private binding.
    pub fn prepare(
        selected: Selection,
        repo: Selection,
        state: &'a Path,
        image: &'a Image,
        evidence: Option<&RemoteEvidence>,
        live: &dyn Fn() -> bool,
    ) -> Result<Self> {
        Self::prepare_inner(selected, repo, state, image, evidence, live, false)
    }
    /// Reversible only. Never accept a delegated root through this path,
    /// even if its assignment has since been released.
    pub fn prepare_local(
        selected: Selection,
        repo: Selection,
        state: &'a Path,
        image: &'a Image,
        live: &dyn Fn() -> bool,
    ) -> Result<Self> {
        Self::prepare_manual(selected, repo, state, image, live, false)
    }
    pub fn prepare_manual(
        selected: Selection,
        repo: Selection,
        state: &'a Path,
        image: &'a Image,
        live: &dyn Fn() -> bool,
        allow_unmerged: bool,
    ) -> Result<Self> {
        Self::prepare_manual_inner(selected, repo, state, image, live, allow_unmerged, false)
    }
    /// A linked checkout inside .wumode/worktrees cannot be parked. Allow
    /// direct removal only after checking both Git indexes and registration.
    pub fn remove_registered(
        path: &Path,
        repo: Selection,
        state: &'a Path,
        image: &'a Image,
        live: &dyn Fn() -> bool,
        allow_unmerged: bool,
    ) -> Result<()> {
        let pins = local_directory(path)?;
        let root = path.canonicalize()?;
        let nested = root.parent() == Some(repo.root.join(".wumode/worktrees").as_path())
            || root.parent() == Some(repo.root.join(".witchup/worktrees").as_path());
        let selected = if nested {
            if cleanup::blocked(Path::new(root.file_name().ok_or("missing")?)) {
                return Err("protected".into());
            }
            Selection {
                root,
                _pins: pins,
                store: None,
            }
        } else {
            Selection::finished(path, true)?
        };
        Self::prepare_manual_inner(selected, repo, state, image, live, allow_unmerged, true)?
            .delete_manual(live)
    }
    fn prepare_manual_inner(
        selected: Selection,
        repo: Selection,
        state: &'a Path,
        image: &'a Image,
        live: &dyn Fn() -> bool,
        allow_unmerged: bool,
        direct: bool,
    ) -> Result<Self> {
        let path = &selected.root;
        let nested =
            direct
                && (path.parent() == Some(repo.root.join(".wumode/worktrees").as_path())
                    || path.parent() == Some(repo.root.join(".witchup/worktrees").as_path()));
        let parked = crate::names::parked_path(path);
        let legacy_parked = {
            let mut held = path.as_os_str().to_os_string();
            held.push(crate::names::LEGACY_PARKED_SUFFIX);
            PathBuf::from(held)
        };
        if !live()
            || (!nested && cleanup::blocked(path))
            || cleanup::blocked(&repo.root)
            || (!nested && path.starts_with(&repo.root))
            || repo.root.starts_with(path)
            || !absent(&parked)
            || !absent(&legacy_parked)
            || crate::names::is_parked(&path.to_string_lossy())
        {
            return Err("unsupported".into());
        }
        let root = checkout_identity(&open(path, true)?)?;
        let _schema = Ledger::open(state)?;
        let db = control(state)?;
        if db.query_row(
            "SELECT EXISTS(SELECT 1 FROM checkout_assignments WHERE root=?)",
            [root],
            |r| r.get::<_, bool>(0),
        )? {
            return Err("delegated".into());
        }
        let local = selected.local_delivery(&repo, state, live)?;
        let refs = repo.root.join(".git/refs/heads");
        if !(direct && allow_unmerged)
            && ((local.included != Some(true)
                && !(allow_unmerged && local.included == Some(false)))
                || branch_path(&repo.root, &repo.root.join(".git"))?.strip_prefix(&refs)?
                    != Path::new("main"))
        {
            return Err("unmerged".into());
        }
        let before = Inspect {
            nested,
            original: path,
            repo: &repo.root,
            state,
            image,
        }
        .preview(path, None, live)?;
        if before.head != local.head || before.target != local.target || !before.fence.unchanged() {
            return Err("changed".into());
        }
        let token = db.query_row("SELECT lower(hex(randomblob(24)))", [], |r| r.get(0))?;
        Ok(Self {
            original: path.clone(),
            selected,
            repo,
            parked,
            state,
            image,
            root,
            execution: None,
            token,
            recovery: false,
            before,
        })
    }
    fn prepare_inner(
        selected: Selection,
        repo: Selection,
        state: &'a Path,
        image: &'a Image,
        evidence: Option<&RemoteEvidence>,
        live: &dyn Fn() -> bool,
        nested: bool,
    ) -> Result<Self> {
        let path = &selected.root;
        let name = path.file_name().and_then(|n| n.to_str()).ok_or("root")?;
        let original = path.with_file_name(crate::names::strip_parked_suffix(name));
        let parked = if crate::names::is_parked(name) {
            path.clone()
        } else {
            crate::names::parked_path(&original)
        };
        let restoring_parked = crate::names::is_parked(name);
        if !live()
            || (!nested
                && ((!restoring_parked && cleanup::blocked(path)) || cleanup::blocked(&original)))
            || (nested
                && (path != &original
                    || evidence.is_none()
                    || path.parent()
                        != Some(repo.root.join(".wumode").join("worktrees").as_path())
                    && path.parent()
                        != Some(repo.root.join(".witchup").join("worktrees").as_path())))
            || path == &repo.root
            || repo.root.starts_with(path)
            || (!nested && path.starts_with(&repo.root))
            || original.parent() != path.parent()
            || !absent(if path == &original {
                &parked
            } else {
                &original
            })
        {
            return Err("unsupported or occupied".into());
        }
        let root = checkout_identity(&open(path, true)?)?;
        let ledger = Ledger::open(state)?;
        let db = control(state)?;
        let assigned: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM checkout_assignments WHERE root=?)",
            [root],
            |r| r.get(0),
        )?;
        let owner = if assigned {
            Some(ledger.released_owner(root)?)
        } else {
            None
        };
        let prior: Option<([u8; 32], String)> = db
            .query_row(
                "SELECT seal,token FROM tree_holds WHERE root=?",
                [root],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let inspect = Inspect {
            nested,
            original: &original,
            repo: &repo.root,
            state,
            image,
        };
        let (before, token, recovery) = if let Some((seal, token)) = prior {
            if evidence.is_some() {
                return Err("restore only".into());
            }
            let admin = git_dir_at(path, &original, &repo.root)?;
            let _admin = local_directory(&admin)?;
            let locked = !absent(&admin.join("locked"));
            if path == &parked && !locked {
                return Err("missing lock".into());
            }
            let before = inspect.preview(path, locked.then_some(token.as_str()), live)?;
            if before.seal != seal {
                return Err("changed hold".into());
            }
            (before, token, true)
        } else {
            if path != &original {
                return Err("unknown hold".into());
            }
            let remote = evidence.ok_or("delivery required")?;
            let binding = remote.binding.as_ref().ok_or("missing binding")?;
            if !matches_owner(owner.ok_or("unassigned")?, binding)
                || remote.state != "merged"
                || remote.checks.is_none()
                || remote.included != Some(true)
                || remote.merge.is_none()
            {
                return Err("different delivery".into());
            }
            let local = selected.local_delivery(&repo, state, live)?;
            if local.included != Some(true) || local.head != remote.head {
                return Err("unmerged checkout".into());
            }
            let before = inspect.preview(path, None, live)?;
            let refs = repo.root.join(".git/refs/heads");
            if before.head != remote.head
                || branch_path(&repo.root, &before.admin)?.strip_prefix(&refs)?
                    != Path::new(&remote.source)
                || branch_path(&repo.root, &repo.root.join(".git"))?.strip_prefix(&refs)?
                    != Path::new(&remote.target)
                || before.target != local.target
                || !before.fence.unchanged()
            {
                return Err("different branch".into());
            }
            let token = db.query_row("SELECT lower(hex(randomblob(24)))", [], |r| r.get(0))?;
            (before, token, false)
        };
        Ok(Self {
            selected,
            repo,
            original,
            parked,
            state,
            image,
            root,
            execution: owner.map(|o| o.execution),
            token,
            recovery,
            before,
        })
    }
    pub fn destination(&self) -> &Path {
        if self.recovery {
            &self.original
        } else {
            &self.parked
        }
    }
    pub fn totals(&self) -> (u64, u64) {
        (self.before.files, self.before.bytes)
    }
    pub fn apply(self, live: &dyn Fn() -> bool) -> Result<()> {
        let state = self.state;
        cleanup::audited(
            state,
            "checkout".into(),
            if self.recovery {
                "tree_restore"
            } else {
                "tree_hold"
            },
            || self.execute(live),
        )
    }
    fn execute(mut self, live: &dyn Fn() -> bool) -> Result<()> {
        let inspect = Inspect {
            nested: false,
            original: &self.original,
            repo: &self.repo.root,
            state: self.state,
            image: self.image,
        };
        let source = self.selected.root.clone();
        let dst = self.destination().to_owned();
        let lock = self.before.admin.join("locked");
        let mut db = control(self.state)?;
        let rules = cleanup::rules(&db)?;
        if cleanup::exclusions(self.state)?.iter().any(|e| {
            let e = PathBuf::from(e.to_string_lossy().to_lowercase());
            let to = PathBuf::from(dst.to_string_lossy().to_lowercase());
            to.starts_with(&e) || e.starts_with(&to)
        }) {
            return Err("protected destination".into());
        }
        if !live() || !self.before.fence.unchanged() {
            return Err("preview expired".into());
        }
        let seal = self.before.seal;
        let target = self.before.target.clone();
        let unchanged = |obs: &Observation| -> Result<()> {
            if !live() || obs.target != target || obs.seal != seal || !obs.fence.unchanged() {
                return Err("changed checkout".into());
            }
            Ok(())
        };
        if !self.recovery {
            unchanged(&inspect.observe(&source, None, live)?)?;
            let n=db.execute(
                "INSERT INTO tree_holds(root,seal,token,phase) SELECT ?1,?2,?3,'pending'
                 WHERE NOT EXISTS(SELECT 1 FROM checkout_assignments WHERE root=?1 AND released IS NULL)
                 AND ((?4 IS NULL AND NOT EXISTS(SELECT 1 FROM checkout_assignments WHERE root=?1))
                 OR ?4=(SELECT execution FROM checkout_assignments WHERE root=?1 ORDER BY rowid DESC LIMIT 1))",
                params![self.root,seal,self.token,self.execution],
            )?;
            if n != 1 || !live() || !self.before.fence.unchanged() {
                return Err("new writer".into());
            }
            let mut f = File::options()
                .write(true)
                .create_new(true)
                .share_mode(0)
                .open(&lock)?;
            f.write_all(marker(&self.token).as_bytes())?;
            f.sync_all()?;
            if db.execute(
                "UPDATE tree_holds SET marker=? WHERE root=? AND token=?",
                params![id(&f)?, self.root, self.token],
            )? != 1
            {
                return Err("marker identity".into());
            }
            #[cfg(test)]
            interrupt(1)?;
        } else {
            if db.execute(
                "UPDATE tree_holds SET phase='returning' WHERE root=? AND seal=? AND token=?",
                params![self.root, seal, self.token],
            )? != 1
            {
                return Err("stale recovery".into());
            }
        }
        drop(self.before);
        if source != dst {
            let mut last = inspect.observe(&source, Some(&self.token), live)?;
            unchanged(&last)?;
            let locked = lock_file(self.state, &last.admin, &self.token)?;
            let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            if cleanup::rules(&tx)? != rules
                || !absent(&dst)
                || !tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM tree_holds WHERE root=? AND seal=? AND token=?)",
                    params![self.root, seal, self.token],
                    |r| r.get::<_, bool>(0),
                )?
            {
                return Err("conflict".into());
            }
            let _parent = local_directory(source.parent().ok_or("parent")?)?;
            last.fence.release_tree(&source)?;
            self.selected._pins.clear();
            let f = File::options()
                .access_mode(FILE_GENERIC_READ | DELETE)
                .share_mode(0)
                .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
                .open(&source)?;
            if f.metadata()?.file_attributes() & UNSAFE != 0
                || checkout_identity(&f)? != self.root
                || !live()
                || !last.fence.unchanged()
            {
                return Err("changed or busy".into());
            }
            cleanup::rename(&f, &dst)?;
            drop((f, locked));
            tx.commit()?;
            #[cfg(test)]
            interrupt(if self.recovery { 3 } else { 2 })?;
        }
        let _dst = local_directory(&dst)?;
        let locked = !absent(&lock);
        if !self.recovery && !locked {
            return Err("lost lock".into());
        }
        let final_state = inspect.observe(&dst, locked.then_some(self.token.as_str()), live)?;
        unchanged(&final_state)?;
        if self.recovery {
            if locked {
                delete_pinned(lock_file(self.state, &final_state.admin, &self.token)?)?;
            }
            #[cfg(test)]
            interrupt(4)?;
            if !absent(&lock) {
                return Err("restore lock".into());
            }
            db.execute(
                "DELETE FROM tree_holds WHERE root=? AND token=?",
                params![self.root, self.token],
            )?;
        } else {
            db.execute(
                "UPDATE tree_holds SET phase='held' WHERE root=? AND token=?",
                params![self.root, self.token],
            )?;
        }
        Ok(())
    }
}
#[cfg(test)]
thread_local! {static STOP:std::cell::Cell<u8>=const{std::cell::Cell::new(0)};}
#[cfg(test)]
fn interrupt(point: u8) -> Result<()> {
    if STOP.get() == point {
        STOP.set(0);
        return Err("simulated interruption".into());
    }
    Ok(())
}
fn matches_owner(
    owner: crate::delegation::Target,
    b: &super::super::github_delivery::HubBinding,
) -> bool {
    b.project == uuid(owner.project)
        && b.ticket == uuid(owner.ticket)
        && b.execution == uuid(owner.execution)
        && b.snapshot == uuid(owner.snapshot)
        && b.digest.len() == 64
}
#[cfg(test)]
#[path = "tree_hold_test.rs"]
mod tests;
