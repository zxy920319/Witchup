use super::*;
use crate::Grant;
use windows_sys::Win32::Foundation::{ERROR_HANDLE_EOF, GetLastError, INVALID_HANDLE_VALUE};

// CopyFile2 also transfers named streams. Do not copy data outside the proof.
pub(crate) fn single_stream(path: &Path) -> Result<()> {
    let mut data = WIN32_FIND_STREAM_DATA::default();
    unsafe {
        let h = FindFirstStreamW(
            wide(path).as_ptr(),
            FindStreamInfoStandard,
            &mut data as *mut _ as _,
            0,
        );
        if h == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error().into());
        }
        let default = data
            .cStreamName
            .starts_with(&[58, 58, 36, 68, 65, 84, 65, 0]);
        let only =
            FindNextStreamW(h, &mut data as *mut _ as _) == 0 && GetLastError() == ERROR_HANDLE_EOF;
        FindClose(h);
        if !default || !only {
            return Err("unsupported streams".into());
        }
    }
    Ok(())
}

fn identity(file: &File) -> Result<[u8; 24]> {
    let mut id = FILE_ID_INFO::default();
    if unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileIdInfo,
            std::ptr::from_mut(&mut id).cast(),
            size_of_val(&id) as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error().into());
    }
    let mut key = [0; 24];
    key[..8].copy_from_slice(&id.VolumeSerialNumber.to_le_bytes());
    key[8..].copy_from_slice(&id.FileId.Identifier);
    Ok(key)
}
fn key(path: &Path) -> [u8; 32] {
    Sha256::digest(path.as_os_str().as_encoded_bytes()).into()
}
/// Mint only from two native selections for staging. A scan grant cannot
/// be supplied as write authority.
#[derive(Clone)]
pub struct CopyRoots {
    source: Grant,
    target: Grant,
}
impl CopyRoots {
    pub fn select(source: &Path, target: &Path, excludes: &[PathBuf]) -> Result<Self> {
        for path in [source, target] {
            if path.components().any(|c| {
                matches!(
                    c.as_os_str()
                        .to_string_lossy()
                        .to_ascii_lowercase()
                        .as_str(),
                    "windows" | "documents" | "inputs" | "outputs" | "snapshots" | "blobs"
                )
            }) {
                return Err("protected root".into());
            }
        }
        Ok(Self {
            source: Grant::local(source, excludes, true)?,
            target: Grant::local(target, excludes, true)?,
        })
    }
    pub fn revoke(&self) {
        self.source.revoke();
        self.target.revoke();
    }
}
struct Stop<'a>(&'a Grant, &'a Grant, &'a AtomicBool);
impl Stopped for Stop<'_> {
    fn stopped(&self) -> bool {
        self.2.load(Ordering::Acquire) || !self.0.active() || !self.1.active()
    }
}
impl Stop<'_> {
    fn check(&self) -> Result<()> {
        if self.stopped() {
            return Err("cancelled".into());
        }
        Ok(())
    }
}
/// Native host only. Fresh grants and preview required even for recovery.
/// Receipts contain opaque keys only and are never interpreted as paths.
pub struct CopyPreview {
    cache: bool,
    aliases: Option<(Vec<Grant>, crate::review::SharedStore)>,
    pair: Option<crate::review::CheckoutPair>,
    source: Grant,
    target: Grant,
    manifest: Manifest,
    existing: Manifest,
    plan: [u8; 32],
    pub files: usize,
    pub bytes: u64,
    remaining: u64,
}
#[derive(Debug, Default)]
pub struct CopyReceipt {
    pub copied: usize,
    pub rechecked: usize,
}
impl CopyPreview {
    pub fn inspect(roots: CopyRoots, cancel: &AtomicBool) -> Result<Self> {
        Self::inspect_bound(roots, cancel, None, false, None)
    }
    pub fn cache(roots: CopyRoots, cancel: &AtomicBool) -> Result<Self> {
        Self::inspect_bound(roots, cancel, None, true, None)
    }
    pub fn shared_cache(
        roots: CopyRoots,
        dependency: &Path,
        state: &Path,
        cancel: &AtomicBool,
    ) -> Result<Self> {
        Self::shared_caches(roots, &[dependency.to_owned()], state, cancel)
    }
    pub fn shared_caches(
        roots: CopyRoots,
        dependencies: &[PathBuf],
        state: &Path,
        cancel: &AtomicBool,
    ) -> Result<Self> {
        if dependencies.is_empty() || dependencies.len() > 16 {
            return Err("dependency selection limit".into());
        }
        let fold = |p: &Path| PathBuf::from(p.to_string_lossy().to_lowercase());
        let mut paths = vec![
            fold(roots.source.staging_root()?),
            fold(roots.target.staging_root()?),
        ];
        let mut grants = BTreeMap::new();
        for dependency in dependencies {
            let grant = Grant::local(dependency, &[state.to_owned()], true)?;
            let dep = grant.staging_root()?;
            if !matches!(
                dep.file_name().and_then(|v| v.to_str()),
                Some(".venv" | "node_modules")
            ) {
                return Err("select a dependency directory".into());
            }
            let folded = fold(dep);
            if paths
                .iter()
                .any(|p| p.starts_with(&folded) || folded.starts_with(p))
            {
                return Err("overlapping dependency".into());
            }
            paths.push(folded);
            if grants.insert(identity(&open(dep, true)?)?, grant).is_some() {
                return Err("duplicate dependency".into());
            }
        }
        let mut store = crate::review::SharedStore::default();
        for grant in grants.values() {
            store.include(grant.staging_root()?, state, &|| {
                !cancel.load(Ordering::Acquire)
                    && grant.active()
                    && roots.source.active()
                    && roots.target.active()
            })?;
        }
        Self::inspect_bound(
            roots,
            cancel,
            None,
            true,
            Some((grants.into_values().collect(), store)),
        )
    }
    pub fn checkouts(
        roots: CopyRoots,
        main: &Path,
        state: &Path,
        cancel: &AtomicBool,
    ) -> Result<Self> {
        if cancel.load(Ordering::Acquire) {
            return Err("cancelled".into());
        }
        let pair = crate::review::CheckoutPair::new(
            roots.source.staging_root()?,
            roots.target.staging_root()?,
            main,
            state,
        )?;
        Self::inspect_bound(roots, cancel, Some(pair), false, None)
    }
    fn inspect_bound(
        roots: CopyRoots,
        cancel: &AtomicBool,
        pair: Option<crate::review::CheckoutPair>,
        cache: bool,
        aliases: Option<(Vec<Grant>, crate::review::SharedStore)>,
    ) -> Result<Self> {
        let CopyRoots { source, target } = roots;
        let cancel = &Stop(&source, &target, cancel);
        cancel.check()?;
        let a = source.staging_root()?;
        let b = target.staging_root()?;
        let mut h = Sha256::new();
        h.update(b"staging-v1");
        if let Some(p) = &pair {
            h.update(b"linked-checkout");
            h.update(p.binding)
        }
        // Preserve the v1 queue and rollback keys for ordinary offline caches.
        // Only a separately granted dependency needs an extra binding.
        if let Some((grants, _)) = &aliases {
            for grant in grants {
                let dep = grant.staging_root()?;
                h.update(b"shared-dependency-v1");
                h.update(key(dep));
                h.update(identity(&open(dep, true)?)?);
            }
        }
        let mut ids = Vec::new();
        for p in [a, b] {
            let id = identity(&open(p, true)?)?;
            ids.push(id);
            h.update(id);
            h.update(key(p));
        }
        if ids[0][..8] == ids[1][..8] {
            return Err("separate volumes required".into());
        }
        let manifest = tree_manifest(
            a,
            cancel,
            pair.as_ref(),
            CacheScope::Source(aliases.as_ref().map(|v| &v.1)).enabled(cache),
        )?;
        let mut bytes = 0u64;
        let mut files = 0;
        for (p, item) in &manifest {
            cancel.check()?;
            h.update(key(p));
            h.update(item.identity);
            if item.link_count == 2 {
                h.update(b"two-links")
            } else if item.link_count > 2 {
                h.update(b"consumers");
                h.update(item.link_count.to_le_bytes())
            }
            h.update(item.modified.to_le_bytes());
            h.update([u8::from(item.digest.is_some())]);
            if let Some(d) = item.digest {
                h.update(d);
                let _parents = local_directory(a.join(p).parent().ok_or("parent")?)?;
                bytes = bytes
                    .checked_add(open(&a.join(p), false)?.metadata()?.len())
                    .ok_or("overflow")?;
                files += 1;
            }
        }
        if files == 0 {
            return Err("no files".into());
        }
        let existing = tree_manifest(
            b,
            cancel,
            pair.as_ref(),
            CacheScope::Destination.enabled(cache),
        )?;
        if existing
            .iter()
            .any(|(p, old)| manifest.get(p).is_none_or(|m| m.digest != old.digest))
        {
            return Err("occupied target".into());
        }
        let mut remaining = bytes;
        for (path, item) in &existing {
            if item.digest.is_some() {
                let full = b.join(path);
                let _parents = local_directory(full.parent().ok_or("parent")?)?;
                remaining = remaining
                    .checked_sub(open(&full, false)?.metadata()?.len())
                    .ok_or("changed target")?;
            }
        }
        Ok(Self {
            remaining,
            aliases,
            cache,
            pair,
            source,
            target,
            manifest,
            existing,
            plan: h.finalize().into(),
            bytes,
            files,
        })
    }
    /// Call after native approval of the preview. Never remove originals, switch
    /// paths or overwrite partial results. A failed intent needs a new review.
    pub fn stage(
        self,
        state: &Path,
        cancel: &AtomicBool,
        after: impl FnMut(usize),
    ) -> Result<CopyReceipt> {
        if self.cache {
            return Err("cache confirmation required".into());
        }
        self.copy_items(state, cancel, after)
    }
    pub fn stage_cache(
        self,
        state: &Path,
        cancel: &AtomicBool,
        after: impl FnMut(usize),
        live: impl Fn() -> bool,
    ) -> Result<CopyReceipt> {
        if self.cache_on_target(state)? || !live() {
            return Err("already active or cancelled".into());
        }
        let mut available = 0;
        if unsafe {
            GetDiskFreeSpaceExW(
                wide(self.target.staging_root()?).as_ptr(),
                &mut available,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        } == 0
        {
            return Err(io::Error::last_os_error().into());
        }
        self.stage_with_capacity(state, cancel, after, live, available)
    }
    fn stage_with_capacity(
        self,
        state: &Path,
        cancel: &AtomicBool,
        after: impl FnMut(usize),
        live: impl Fn() -> bool,
        available: u64,
    ) -> Result<CopyReceipt> {
        self.require_capacity(available)?;
        let receipt = self.copy_items(state, cancel, after)?;
        self.switch_cache(state, cancel, true, live)?;
        Ok(receipt)
    }
    // A lower bound only. Allocation and racing writers can still fail a
    // later copy, which must leave the previous route intact.
    pub fn require_capacity(&self, available: u64) -> Result<()> {
        if self.remaining > available {
            return Err("insufficient space".into());
        }
        Ok(())
    }
    fn copy_items(
        &self,
        state: &Path,
        cancel: &AtomicBool,
        mut after: impl FnMut(usize),
    ) -> Result<CopyReceipt> {
        let cancel = &Stop(&self.source, &self.target, cancel);
        cancel.check()?;
        let a = self.source.staging_root()?;
        let b = self.target.staging_root()?;
        let state = fs::canonicalize(state)?;
        if state.starts_with(a) || state.starts_with(b) {
            return Err("overlapping state".into());
        }
        if let Some(p) = &self.pair {
            p.review(&state)?;
        }
        for root in [a, b] {
            crate::coordinator::Ledger::require_idle(&state, &local_directory(root)?)?
        }
        let db = control(&state)?;
        db.execute_batch("CREATE TABLE IF NOT EXISTS staging_items(plan BLOB NOT NULL,item BLOB NOT NULL,phase TEXT NOT NULL CHECK(phase IN ('queued','intent','verified')),object BLOB,PRIMARY KEY(plan,item))")?;
        let plan = self.plan;
        let tx = db.unchecked_transaction()?;
        let count: usize = tx.query_row(
            "SELECT count(*) FROM staging_items WHERE plan=?",
            [plan],
            |r| r.get(0),
        )?;
        if count == 0 && self.existing.is_empty() {
            for p in self.manifest.keys() {
                tx.execute(
                    "INSERT INTO staging_items VALUES(?,?,'queued',NULL)",
                    params![plan, key(p)],
                )?;
            }
        } else if count != self.manifest.len() {
            return Err("unknown queue or occupied target".into());
        }
        // Refuse the entire preview before writing any earlier sibling if
        // even one later item is occupied, missing or linked to an old id.
        for p in self.manifest.keys() {
            let (phase, object): (String, Option<[u8; 24]>) = tx.query_row(
                "SELECT phase,object FROM staging_items WHERE plan=? AND item=?",
                params![plan, key(p)],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            match (phase.as_str(), object, self.existing.get(p)) {
                ("queued", None, None) | ("intent", None, _) => {}
                ("verified", Some(id), Some(proof)) if proof.identity == id[8..] => {}
                _ => return Err("queue preflight failed".into()),
            }
        }
        tx.commit()?;
        if tree_manifest(
            a,
            cancel,
            self.pair.as_ref(),
            CacheScope::Source(self.aliases.as_ref().map(|v| &v.1)).enabled(self.cache),
        )? != self.manifest
            || tree_manifest(
                b,
                cancel,
                self.pair.as_ref(),
                CacheScope::Destination.enabled(self.cache),
            )? != self.existing
        {
            return Err("preview expired".into());
        }
        let mut receipt = CopyReceipt::default();
        // Pin staged directories until verification. A parent substitution must not
        // redirect a later item even if its leaf name is still absent.
        let mut pins = Vec::new();
        for (relative, proof) in &self.manifest {
            cancel.check()?;
            if let Some(p) = &self.pair {
                p.check()?;
            }
            let (from, to) = (a.join(relative), b.join(relative));
            let _source = local_directory(from.parent().ok_or("source")?)?;
            let _dest = local_directory(to.parent().ok_or("target")?)?;
            let item = key(relative);
            let (phase, object): (String, Option<[u8; 24]>) = db.query_row(
                "SELECT phase,object FROM staging_items WHERE plan=? AND item=?",
                params![plan, item],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            let exists = self.existing.get(relative);
            if phase == "queued" && exists.is_some() || phase == "verified" && exists.is_none() {
                return Err("receipt mismatch".into());
            }
            let file = proof.digest.is_some();
            let src = if file {
                verified_copy_file(&from, proof, true, cancel)?.0
            } else {
                open(&from, true)?
            };
            let _alias = if proof.link_count > 1 {
                let (grants, store) = self.aliases.as_ref().ok_or("missing shared binding")?;
                for grant in grants {
                    grant.staging_root()?;
                }
                Some(store.pin_consumers(&src, proof.link_count)?)
            } else {
                None
            };
            if identity(&src)?[8..] != proof.identity {
                return Err("source replaced".into());
            }
            if exists.is_none() {
                if db.execute("UPDATE staging_items SET phase='intent' WHERE plan=? AND item=? AND phase=? AND object IS NULL",params![plan,item,phase])?!=1{return Err("queue changed".into())}
                cancel.check()?;
                if file {
                    copy(&from, &to, cancel)?;
                } else {
                    fs::create_dir(&to)?;
                }
            }
            let dst = if file {
                verified_copy_file(&to, proof, false, cancel)?.0
            } else {
                open(&to, true)?
            };
            let observed = identity(&dst)?;
            if exists.is_some_and(|p| p.identity != observed[8..])
                || (phase == "verified" && object != Some(observed))
            {
                return Err("target replaced".into());
            }
            cancel.check()?;
            if phase!="verified" && db.execute("UPDATE staging_items SET phase='verified',object=? WHERE plan=? AND item=? AND phase='intent'",params![observed,plan,item])?!=1{return Err("receipt conflict".into())}
            if file {
                if exists.is_none() {
                    receipt.copied += 1
                } else {
                    receipt.rechecked += 1
                }
                after(receipt.copied + receipt.rechecked)
            } else {
                pins.push(dst);
                pins.push(src);
            }
        }
        if tree_manifest(
            a,
            cancel,
            self.pair.as_ref(),
            CacheScope::Source(self.aliases.as_ref().map(|v| &v.1)).enabled(self.cache),
        )? != self.manifest
            || !same_data(
                &self.manifest,
                &tree_manifest(
                    b,
                    cancel,
                    self.pair.as_ref(),
                    CacheScope::Destination.enabled(self.cache),
                )?,
            )
        {
            return Err("final verification failed".into());
        }
        cancel.check()?;
        if let Some(p) = &self.pair {
            p.review(&state)?;
        }
        Ok(receipt)
    }
}

// Private cache rehearsal only. Never write user config or persist a path
// capability. Both locations must be granted again after restart.
impl CopyPreview {
    fn cache_db(&self, state: &Path) -> Result<(rusqlite::Connection, [u8; 32])> {
        let a = self.source.staging_root()?;
        let b = self.target.staging_root()?;
        let state = fs::canonicalize(state)?;
        if self.pair.is_some() || state.starts_with(a) || state.starts_with(b) {
            return Err("invalid cache roots".into());
        }
        for root in [a, b] {
            crate::coordinator::Ledger::require_idle(&state, &local_directory(root)?)?
        }
        let db = control(&state)?;
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS cache_rehearsal(
            source BLOB PRIMARY KEY NOT NULL, plan BLOB UNIQUE NOT NULL)",
        )?;
        Ok((db, key(a)))
    }
    pub fn cache_on_target(&self, state: &Path) -> Result<bool> {
        let (db, source) = self.cache_db(state)?;
        Self::route(&db, source, self.plan)
    }
    fn route(db: &rusqlite::Connection, source: [u8; 32], plan: [u8; 32]) -> Result<bool> {
        use rusqlite::OptionalExtension;
        match db
            .query_row(
                "SELECT plan FROM cache_rehearsal WHERE source=?",
                [source],
                |r| r.get::<_, [u8; 32]>(0),
            )
            .optional()?
        {
            None => Ok(false),
            Some(p) if p == plan => Ok(true),
            _ => Err("other cache binding".into()),
        }
    }
    /// On failure SQLite restores the previous route, including on process
    /// termination. The caller must separately approve either direction.
    pub fn switch_cache(
        &self,
        state: &Path,
        cancel: &AtomicBool,
        to_target: bool,
        live: impl Fn() -> bool,
    ) -> Result<()> {
        let cancel = &Stop(&self.source, &self.target, cancel);
        cancel.check()?;
        let a = self.source.staging_root()?;
        let b = self.target.staging_root()?;
        let (mut db, source) = self.cache_db(state)?;
        if !live()
            || tree_manifest(
                a,
                cancel,
                None,
                CacheScope::Source(self.aliases.as_ref().map(|v| &v.1)).enabled(self.cache),
            )? != self.manifest
        {
            return Err("source changed".into());
        }
        let target = tree_manifest(b, cancel, None, CacheScope::Destination.enabled(self.cache))?;
        if !same_data(&self.manifest, &target) {
            return Err("cache mismatch".into());
        }
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if Self::route(&tx, source, self.plan)? == to_target {
            return Err("stale route".into());
        }
        for (path, proof) in &target {
            cancel.check()?;
            let id: [u8; 24] = tx.query_row(
                "SELECT object FROM staging_items WHERE plan=? AND item=? AND phase='verified'",
                params![self.plan, key(path)],
                |r| r.get(0),
            )?;
            if id[8..] != proof.identity {
                return Err("cache replaced".into());
            }
        }
        if to_target {
            tx.execute(
                "INSERT INTO cache_rehearsal VALUES(?,?)",
                params![source, self.plan],
            )?;
        } else {
            tx.execute(
                "DELETE FROM cache_rehearsal WHERE source=? AND plan=?",
                params![source, self.plan],
            )?;
        }
        if Self::route(&tx, source, self.plan)? != to_target
            || !live()
            || tree_manifest(b, cancel, None, CacheScope::Destination.enabled(self.cache))?
                != target
            || tree_manifest(
                a,
                cancel,
                None,
                CacheScope::Source(self.aliases.as_ref().map(|v| &v.1)).enabled(self.cache),
            )? != self.manifest
            || !live()
        {
            return Err("route verification".into());
        }
        cancel.check()?;
        tx.commit()?;
        Ok(())
    }
}

// The sole database accepted in cache mode is a closed pnpm v11 index.
// The caller holds its non-writable, non-replaceable file and parent handles.
// Use immutable mode so SQLite cannot create journals or recover a live DB.
pub(super) fn verify_index(path: &Path, file: &File) -> Result<()> {
    use rusqlite::{Connection, OpenFlags};
    if file.metadata()?.is_dir()
        || links(file)? != 1
        || !(512..=134217728).contains(&file.metadata()?.len())
    {
        return Err("invalid package index".into());
    }
    for suffix in ["-wal", "-shm", "-journal"] {
        let mut side = path.as_os_str().to_owned();
        side.push(suffix);
        if !matches!(fs::symlink_metadata(&side),Err(e) if e.kind()==io::ErrorKind::NotFound) {
            return Err("live index".into());
        }
    }
    let raw = path.to_str().ok_or("index path")?;
    let local = raw.strip_prefix(r"\\?\").unwrap_or(raw);
    if local.contains(['?', '#', '%']) {
        return Err("ambiguous path".into());
    }
    let uri = format!("file:///{}?mode=ro&immutable=1", local.replace('\\', "/"));
    let db = Connection::open_with_flags(
        uri,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    )?;
    db.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA query_only=ON; PRAGMA temp_store=MEMORY")?;
    let valid:bool=db.query_row("SELECT count(*)=2 AND sum(name IN ('package_index','package_index_alias'))=2 FROM sqlite_schema WHERE type='table'",[],|r|r.get(0))?;
    if !valid || db.query_row("PRAGMA quick_check(1)", [], |r| r.get::<_, String>(0))? != "ok" {
        return Err("invalid index".into());
    }
    Ok(())
}

#[cfg(test)]
mod capacity_tests {
    use super::*;
    #[test]
    fn insufficient_capacity_preserves_source_and_route() -> Result<()> {
        let src = tempfile::tempdir()?;
        let dst = tempfile::tempdir_in(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .ancestors()
                .nth(2)
                .unwrap()
                .join("target"),
        )?;
        let state = tempfile::tempdir()?;
        let item = src.path().join("item");
        fs::write(&item, b"fixture")?;
        let cancel = AtomicBool::new(false);
        let inspect =
            || CopyPreview::cache(CopyRoots::select(src.path(), dst.path(), &[])?, &cancel);
        let dir = state.path();
        assert!(!inspect()?.cache_on_target(dir)?);
        let err = inspect()?
            .stage_with_capacity(dir, &cancel, |_| panic!("unexpected copy"), || true, 6)
            .unwrap_err();
        assert_eq!(err.to_string(), "insufficient space");
        assert_eq!(fs::read(&item)?, b"fixture");
        assert!(dst.path().read_dir()?.next().is_none());
        assert!(!inspect()?.cache_on_target(dir)?);
        let receipt = inspect()?.stage_cache(dir, &cancel, |_| {}, || true)?;
        assert_eq!(receipt.copied, 1);
        assert!(inspect()?.cache_on_target(dir)?);
        assert_eq!(fs::read(&item)?, fs::read(dst.path().join("item"))?);
        inspect()?.switch_cache(dir, &cancel, false, || true)?;
        assert!(!inspect()?.cache_on_target(dir)?);
        Ok(())
    }
}
