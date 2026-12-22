//! Explicit post-completion dependency parking. No Git commands, installs or deletion.
use super::*;
use crate::{Image, cleanup, scan::local_directory, store::control};
use rusqlite::{OptionalExtension, params};
use std::os::windows::fs::OpenOptionsExt;
use witchup_file_worker::{Request, Worker};

#[path = "local_git.rs"]
mod local_git;
#[path = "tree_hold.rs"]
mod tree_hold;
pub use local_git::LocalDelivery;
pub use tree_hold::{BuildTarget, CheckoutRemoval, TreeHold};
#[path = "compact_hold.rs"]
mod compact_hold;
#[path = "shared_store.rs"]
mod shared_store;
pub use compact_hold::SpaceChange;
pub(crate) use shared_store::Store as SharedStore;
fn check_scope(dir: &Path, root: &Path, main: &Path) -> Result<()> {
    check_paths(dir, root, main, false)
}
fn check_paths(dir: &Path, root: &Path, main: &Path, own_hold: bool) -> Result<()> {
    let mut exclusions = cleanup::exclusions(dir)?;
    exclusions.push(dir.canonicalize()?);
    for p in [root, main] {
        crate::coordinator::Ledger::require_available(
            dir,
            &local_directory(p)?,
            own_hold && p == root,
        )?;
        let folded = PathBuf::from(p.to_string_lossy().to_lowercase());
        if p.parent().and_then(Path::parent).is_none()
            || exclusions.iter().any(|e| {
                let e = PathBuf::from(e.to_string_lossy().to_lowercase());
                folded.starts_with(&e) || e.starts_with(&folded)
            })
        {
            return Err("protected root".into());
        }
    }
    Ok(())
}
const UNSAFE: u32 = FILE_ATTRIBUTE_REPARSE_POINT
    | FILE_ATTRIBUTE_OFFLINE
    | FILE_ATTRIBUTE_ENCRYPTED
    | FILE_ATTRIBUTE_SYSTEM
    | FILE_ATTRIBUTE_RECALL_ON_OPEN
    | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS;
fn absent(p: &Path) -> bool {
    matches!(fs::symlink_metadata(p),Err(e) if e.kind()==io::ErrorKind::NotFound)
}
pub(super) fn exclusive(path: &Path) -> io::Result<File> {
    let f = File::options()
        .read(true)
        .share_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    if f.metadata()?.file_attributes() & UNSAFE != 0 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(f)
}
fn id(f: &File) -> Result<[u8; 24]> {
    let key = identity(f)?;
    let mut buf = [0; 24];
    buf[..8].copy_from_slice(&key.0.to_le_bytes());
    buf[8..].copy_from_slice(&key.1);
    Ok(buf)
}
fn marker_text(p: &Path) -> Result<String> {
    use std::io::Read;
    let f = exclusive(p)?;
    if links(&f)? != 1 || f.metadata()?.len() > 4096 {
        return Err("invalid git marker".into());
    }
    let mut text = String::new();
    f.take(4097).read_to_string(&mut text)?;
    Ok(text.trim_end().replace('/', "\\"))
}
// Check the local branch tip as well as symbolic HEAD. Packed or detached
// references remain unknown. Accept only simple components under refs/heads.
fn branch_path(main: &Path, admin: &Path) -> Result<PathBuf> {
    let line = marker_text(&admin.join("HEAD"))?;
    let tail = line
        .strip_prefix(r"ref: refs\heads\")
        .ok_or("no local branch")?;
    let mut path = main.join(".git").join("refs").join("heads");
    for piece in tail.split('\\') {
        if piece.is_empty()
            || piece.starts_with('.')
            || piece.ends_with('.')
            || piece.ends_with(".lock")
            || private(piece)
            || !piece
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
        {
            return Err("unsupported branch".into());
        }
        path.push(piece);
    }
    Ok(path)
}
fn branch(main: &Path, admin: &Path) -> Result<(Vec<File>, PathBuf)> {
    let path = branch_path(main, admin)?;
    let pins = local_directory(path.parent().ok_or("branch")?)?;
    let mut lock = path.as_os_str().to_owned();
    lock.push(".lock");
    if !absent(Path::new(&lock)) || !fs::symlink_metadata(&path)?.is_file() {
        return Err("branch unavailable".into());
    }
    Ok((pins, path))
}
// Display registration metadata only. Never follow a gitdir supplied by a repository.
pub fn registrations(path: &Path) -> Result<Vec<(String, String, bool)>> {
    let _root = local_directory(path)?;
    let dot = path.join(".git");
    let _dot = open(&dot, true)?;
    let head = |p: &Path| -> String {
        let Ok(line) = marker_text(&p.join("HEAD")) else {
            return "分支未知".into();
        };
        if let Some(branch) = line.strip_prefix(r"ref: refs\heads\")
            && branch.len() <= 256
            && !branch.chars().any(char::is_control)
        {
            return branch.replace('\\', "/");
        }
        "分离头指针或分支未知".into()
    };
    let mut list = vec![(path.display().to_string(), head(&dot), false)];
    let base = dot.join("worktrees");
    if absent(&base) {
        return Ok(list);
    }
    let _pins = local_directory(&base)?;
    for item in fs::read_dir(&base)?.take(256) {
        let dir = item?.path();
        let Ok(_pin) = open(&dir, true) else { continue };
        if marker_text(&dir.join("commondir")).as_deref().ok() != Some(r"..\..") {
            continue;
        }
        let Ok(raw) = marker_text(&dir.join("gitdir")) else {
            continue;
        };
        let Some(target) = raw.strip_suffix(r"\.git") else {
            continue;
        };
        if target.chars().any(char::is_control)
            || target.as_bytes().get(1) != Some(&b':')
            || !Path::new(target).is_absolute()
        {
            continue;
        }
        list.push((target.to_owned(), head(&dir), !absent(&dir.join("locked"))))
    }
    Ok(list)
}
fn git_dir(root: &Path, main: &Path) -> Result<PathBuf> {
    git_dir_at(root, root, main)
}
fn git_dir_at(root: &Path, registered: &Path, main: &Path) -> Result<PathBuf> {
    let dot = main.join(".git");
    let _pin = open(&dot, true)?;
    if root == main {
        return Ok(dot);
    }
    // Never open a path taken from a gitfile. Bind its single final component
    // under the independently selected main checkout and verify both directions.
    let marker = root.join(".git");
    let line = marker_text(&marker)?;
    let text = line.strip_prefix("gitdir: ").ok_or("gitdir")?;
    let name = Path::new(text)
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("gitdir")?;
    if private(name) || name.contains(':') || name.ends_with(['.', ' ']) {
        return Err("bad name".into());
    }
    let admin = dot.join("worktrees").join(name);
    let same = |p: &Path, s: &str| {
        p.to_str()
            .and_then(|x| x.strip_prefix(r"\\?\"))
            .is_some_and(|x| x.eq_ignore_ascii_case(s))
    };
    if !same(&admin, text) {
        return Err("wrong repository".into());
    }
    let _pins = local_directory(&admin)?;
    if marker_text(&admin.join("commondir"))? != r"..\.."
        || !same(
            &registered.join(".git"),
            &marker_text(&admin.join("gitdir"))?,
        )
    {
        return Err("wrong checkout".into());
    }
    Ok(admin)
}

#[derive(Default, PartialEq, Eq)]
struct Snapshot {
    files: BTreeMap<PathBuf, [u8; 32]>,
    count: u64,
    standalone: BTreeMap<PathBuf, (u64, bool)>,
    shared: u64,
    bytes: u64,
}
struct Probe<'a> {
    expected: Option<local_git::Expected>,
    worker: Worker,
    store: shared_store::Store,
    live: &'a dyn Fn() -> bool,
    seq: u64,
    out: Snapshot,
    fence: Option<&'a mut crate::refresh::Refresh>,
}
impl Probe<'_> {
    fn walk(&mut self, path: &Path, key: &Path, is_dep: bool, content: bool) -> Result<()> {
        if self.out.files.len() >= 100_000 || key.components().count() > 64 || !(self.live)() {
            return Err("limit or cancelled".into());
        }
        let m = fs::symlink_metadata(path)?;
        if m.file_attributes() & UNSAFE != 0 {
            return Err("unsupported".into());
        }
        let expected = match self.expected.as_mut() {
            Some(matrix) => {
                let item = matrix.remove(key).ok_or("untracked or ignored entry")?;
                if item.is_none() != m.is_dir() {
                    return Err("unexpected file type".into());
                }
                item
            }
            None => None,
        };
        let mut h = Sha256::new();
        if m.is_dir() {
            let pin = open(path, true)?;
            if let Some(f) = &mut self.fence {
                f.guard(path)?;
            }
            h.update(id(&pin)?);
            self.out.files.insert(key.into(), h.finalize().into());
            for e in fs::read_dir(path)? {
                let e = e?;
                let name = e.file_name();
                let n = name.to_str().ok_or("name")?;
                if private(n)
                    || n.eq_ignore_ascii_case(".gitmodules")
                    || matches!(
                        n.to_ascii_lowercase().rsplit('.').next(),
                        Some("db" | "sqlite" | "sqlite3" | "vhdx")
                    )
                {
                    return Err("protected".into());
                }
                self.walk(&e.path(), &key.join(n), is_dep, content)?;
            }
        } else {
            let f = exclusive(path)?;
            let (f, _pins) = match links(&f)? {
                1 => {
                    if is_dep
                        && f.metadata()?.len() >= 65536
                        && f.metadata()?.file_attributes()
                            & (FILE_ATTRIBUTE_SPARSE_FILE | FILE_ATTRIBUTE_READONLY)
                            == 0
                    {
                        self.out.standalone.insert(
                            key.to_owned(),
                            (
                                f.metadata()?.len(),
                                f.metadata()?.file_attributes() & FILE_ATTRIBUTE_COMPRESSED != 0,
                            ),
                        );
                    }
                    (f, Vec::new())
                }
                2 if is_dep => {
                    self.out.shared += 1;
                    self.store.verify(path, f)?
                }
                _ => return Err("unverified shared link".into()),
            };
            h.update(id(&f)?);
            let meta = f.metadata()?;
            if self.expected.is_some() {
                self.out.bytes = self.out.bytes.checked_add(meta.len()).ok_or("size")?
            }
            h.update(meta.last_write_time().to_le_bytes());
            h.update(meta.len().to_le_bytes());
            if content {
                crate::transfer::single_stream(path)?;
                self.seq += 1;
                let reply = self.worker.inspect(
                    Request {
                        job: 1,
                        sequence: self.seq,
                        hash: true,
                    },
                    &f,
                    self.live,
                )?;
                let digest = reply.digest.ok_or("digest")?;
                if expected.is_some_and(|want| want != digest) {
                    return Err("modified file".into());
                }
                h.update(digest);
            }
            if is_dep {
                self.out.count += 1;
                self.out.bytes = self.out.bytes.checked_add(meta.len()).ok_or("overflow")?;
            }
            self.out.files.insert(key.into(), h.finalize().into());
        }
        Ok(())
    }
}
pub struct DependencyPlan<'a> {
    root: &'a Selection,
    main: &'a Selection,
    dir: &'a Path,
    image: &'a Image,
    name: &'static str,
    held: &'static str,
    manifests: [&'static str; 2],
    restore: bool,
    before: Snapshot,
    scope: [u8; 24],
}
impl Selection {
    pub fn dependencies<'a>(
        &'a self,
        main: &'a Selection,
        dir: &'a Path,
        image: &'a Image,
        tool: &str,
        restore: bool,
        live: &dyn Fn() -> bool,
    ) -> Result<DependencyPlan<'a>> {
        let (name, held, manifests) = match tool {
            "pnpm" => (
                "node_modules",
                ".witchup-held-pnpm",
                ["package.json", "pnpm-lock.yaml"],
            ),
            "uv" => (".venv", ".witchup-held-uv", ["pyproject.toml", "uv.lock"]),
            _ => return Err("unknown tool".into()),
        };
        let mut p = DependencyPlan {
            root: self,
            main,
            dir,
            image,
            name,
            held,
            manifests,
            restore,
            before: Snapshot::default(),
            scope: id(&open(&self.root, true)?)?,
        };
        p.before = p.snapshot(restore, live, None)?;
        if restore {
            p.verify_record()?
        }
        Ok(p)
    }
}
impl DependencyPlan<'_> {
    /// A preview grants no permission to mutate. Check the same checkout again
    /// after traversing the target history and reject changed dependency state.
    pub fn preview_delivery(&self, live: &dyn Fn() -> bool) -> Result<Option<bool>> {
        if self.restore || self.root.root == self.main.root || !live() {
            return Err("select linked tree".into());
        }
        let before = self.root.local_delivery(self.main, self.dir, live)?;
        if self.snapshot(false, live, None)? != self.before {
            return Err("changed".into());
        }
        let after = self.root.local_delivery(self.main, self.dir, live)?;
        if !live()
            || before.head != after.head
            || before.target != after.target
            || before.included != after.included
        {
            return Err("delivery changed".into());
        }
        Ok(after.included)
    }
    pub fn shared(&self) -> u64 {
        self.before.shared
    }
    pub fn totals(&self) -> (u64, u64) {
        (self.before.count, self.before.bytes)
    }
    fn path(&self, held: bool) -> PathBuf {
        if held {
            self.root.root.join(self.held).join("payload")
        } else {
            self.root.root.join(self.name)
        }
    }
    // Never expose previously ignored packages as untracked files to git add.
    // The marker is created only inside a newly created, pinned directory.
    fn wrapper(&self, create: bool) -> Result<Option<(File, File)>> {
        use std::io::{Read, Write};
        let path = self.root.root.join(self.held);
        let fresh = absent(&path);
        if fresh {
            if !create {
                return Ok(None);
            }
            fs::create_dir(&path)?;
        }
        let pin = open(&path, true)?;
        let marker = path.join(".gitignore");
        if fresh {
            let mut f = File::create_new(&marker)?;
            f.write_all(b"*\n")?;
            f.sync_all()?;
        }
        let mut f = open(&marker, false)?;
        let mut bytes = [0; 2];
        if links(&f)? != 1 || f.metadata()?.len() != 2 {
            return Err("unexpected marker".into());
        }
        f.read_exact(&mut bytes)?;
        if bytes != *b"*\n" {
            return Err("changed marker".into());
        }
        for e in fs::read_dir(&path)? {
            if !matches!(e?.file_name().to_str(), Some(".gitignore" | "payload")) {
                return Err("unexpected hold".into());
            }
        }
        Ok(Some((pin, f)))
    }
    fn snapshot(
        &self,
        held: bool,
        live: &dyn Fn() -> bool,
        mut fence: Option<&mut crate::refresh::Refresh>,
    ) -> Result<Snapshot> {
        let root = &self.root.root;
        let main = &self.main.root;
        check_scope(self.dir, root, main)?;
        let _wrapper = self.wrapper(false)?;
        if !live() || !absent(&self.path(!held)) {
            return Err("occupied".into());
        }
        let admin = git_dir(root, main)?;
        let _pins = local_directory(&admin)?;
        for p in [&admin, &main.join(".git")] {
            for lock in [
                "locked",
                "index.lock",
                "HEAD.lock",
                "config.lock",
                "rebase-apply",
                "rebase-merge",
                "MERGE_HEAD",
                "CHERRY_PICK_HEAD",
                "modules",
            ] {
                if !absent(&p.join(lock)) {
                    return Err("git busy".into());
                }
            }
        }
        let (_ref_pins, tip) = branch(main, &admin)?;
        if let Some(f) = &mut fence {
            for p in [
                root.as_path(),
                admin.as_path(),
                tip.parent().ok_or("branch")?,
                &root.join(self.held),
            ] {
                f.guard(p)?;
            }
        }
        let mut probe = Probe {
            expected: None,
            store: shared_store::Store::collect(self.root.store.as_deref(), self.dir, live)?,
            fence,
            worker: Worker::spawn(&self.image.path, self.image.digest, |_| Ok(()))?,
            live,
            seq: 0,
            out: Snapshot::default(),
        };
        probe.walk(&tip, Path::new(".git/tip"), false, true)?;
        local_git::untracked(&exclusive(&admin.join("index"))?, self.name, self.held)?;
        for name in ["HEAD", "index"] {
            let path = admin.join(name);
            if !fs::symlink_metadata(&path)?.is_file() {
                return Err("invalid git state".into());
            }
            probe.walk(&path, &Path::new(".git").join(name), false, true)?;
        }
        for name in self.manifests {
            if !fs::symlink_metadata(root.join(name))?.is_file() {
                return Err("manifest missing".into());
            }
        }
        let dep = self.path(held);
        if !fs::symlink_metadata(&dep)?.is_dir() {
            return Err("expected directory".into());
        }
        for e in fs::read_dir(root)? {
            let e = e?;
            let n = e.file_name();
            let name = n.to_str().ok_or("name")?;
            if name == self.held {
                if held {
                    probe.walk(&dep, Path::new(self.name), true, true)?;
                }
                continue;
            }
            if name == ".git" {
                continue;
            }
            if e.path() == dep {
                probe.walk(&dep, Path::new(self.name), true, true)?;
                continue;
            }
            if private(name)
                || name.eq_ignore_ascii_case(".gitmodules")
                || matches!(
                    name.to_ascii_lowercase().rsplit('.').next(),
                    Some("db" | "sqlite" | "sqlite3" | "vhdx")
                )
            {
                return Err("protected".into());
            }
            probe.walk(
                &e.path(),
                Path::new(name),
                false,
                self.manifests.contains(&name),
            )?;
        }
        probe.worker.finish()?;
        if probe.out.count == 0
            || !live()
            || self
                .manifests
                .iter()
                .any(|n| !probe.out.files.contains_key(Path::new(n)))
        {
            return Err("incomplete".into());
        }
        Ok(probe.out)
    }
    fn seal(&self) -> [u8; 32] {
        let mut h = Sha256::new();
        h.update(self.scope);
        for (key, value) in &self.before.files {
            if key.starts_with(self.name) || self.manifests.iter().any(|n| key == Path::new(n)) {
                h.update(key.as_os_str().as_encoded_bytes());
                h.update([0]);
                h.update(value);
            }
        }
        h.finalize().into()
    }
    fn db(&self) -> Result<rusqlite::Connection> {
        let c = control(self.dir)?;
        c.execute_batch("CREATE TABLE IF NOT EXISTS dependency_holds(scope BLOB,name TEXT,seal BLOB NOT NULL, PRIMARY KEY(scope,name))")?;
        Ok(c)
    }
    fn verify_record(&self) -> Result<()> {
        let prior: Option<[u8; 32]> = self
            .db()?
            .query_row(
                "SELECT seal FROM dependency_holds WHERE scope=? AND name=?",
                params![self.scope, self.name],
                |r| r.get(0),
            )
            .optional()?;
        if prior != Some(self.seal()) {
            return Err("unverified hold".into());
        }
        Ok(())
    }
    pub fn apply(self, live: &dyn Fn() -> bool) -> Result<()> {
        cleanup::audited(
            self.dir,
            self.name.into(),
            if self.restore {
                "dependency_restore"
            } else {
                "dependency_hold"
            },
            || {
                let seal = self.seal();
                let mut c = self.db()?;
                let rules = cleanup::rules(&c)?;
                if !live() {
                    return Err("revoked".into());
                }
                // Don't create even the ignore marker for a stale selection.
                if !self.restore
                    && absent(&self.root.root.join(self.held))
                    && self.snapshot(false, live, None)? != self.before
                {
                    return Err("preview changed".into());
                }
                let _wrapper = self.wrapper(!self.restore)?.ok_or("missing hold")?;
                let mut fence = crate::refresh::Refresh::new();
                if self.snapshot(self.restore, live, Some(&mut fence))? != self.before {
                    return Err("preview changed".into());
                }
                if !live() {
                    return Err("revoked".into());
                }
                if self.restore {
                    self.verify_record()?
                } else {
                    if !absent(&self.path(true)) {
                        return Err("hold exists".into());
                    }
                    c.execute("INSERT INTO dependency_holds VALUES(?,?,?) ON CONFLICT(scope,name) DO UPDATE SET seal=excluded.seal",params![self.scope,self.name,seal])?;
                }
                let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
                if cleanup::rules(&tx)? != rules {
                    return Err("rules changed".into());
                }
                let admin = git_dir(&self.root.root, &self.main.root)?;
                let _pins = local_directory(&admin)?;
                let (_ref_pins, tip) = branch(&self.main.root, &admin)?;
                let _tip = exclusive(&tip)?;
                let _head = exclusive(&admin.join("HEAD"))?;
                let _index = exclusive(&admin.join("index"))?;
                local_git::untracked(&_index, self.name, self.held)?;
                if ["index.lock", "HEAD.lock", "locked"]
                    .iter()
                    .any(|name| !absent(&admin.join(name)))
                {
                    return Err("git busy".into());
                }
                let src = self.path(self.restore);
                let dst = self.path(!self.restore);
                fence.release_tree(&src)?;
                let f = File::options()
                    .access_mode(FILE_GENERIC_READ | DELETE)
                    .share_mode(0)
                    .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
                    .open(&src)?;
                if f.metadata()?.file_attributes() & UNSAFE != 0
                    || self.before.files.get(Path::new(self.name))
                        != Some(&Sha256::digest(id(&f)?).into())
                    || !live()
                    || !fence.unchanged()
                {
                    return Err("changed".into());
                }
                cleanup::rename(&f, &dst)?;
                drop(f);
                tx.commit()?;
                drop((_tip, _head, _index));
                if self.snapshot(!self.restore, live, None)? != self.before {
                    return Err("inspect both paths".into());
                }
                if self.restore {
                    c.execute(
                        "DELETE FROM dependency_holds WHERE scope=? AND name=? AND seal=?",
                        params![self.scope, self.name, seal],
                    )?;
                }
                Ok(())
            },
        )
    }
}

// The two existing linked registrations remain in place. No Git command,
// new branch, worktree registration or automatic cutover is implied.
pub(crate) struct CheckoutPair {
    _pins: Vec<File>,
    locks: Vec<PathBuf>,
    ref_locks: Vec<PathBuf>,
    pub(crate) binding: [u8; 32],
    state: PathBuf,
    roots: [PathBuf; 3],
}
impl CheckoutPair {
    pub(crate) fn new(a: &Path, b: &Path, main: &Path, state: &Path) -> Result<Self> {
        let selected = Selection::finished(main, true)?;
        let main = &selected.root;
        let mut pins = local_directory(main)?;
        let mut locks = vec![main.join(".git")];
        let mut common = None;
        let mut names = Vec::new();
        let mut ref_locks = Vec::new();
        let mut binding = Sha256::new();
        for root in [a, b] {
            if root == main {
                return Err("main checkout".into());
            }
            check_scope(state, root, main)?;
            let admin = git_dir(root, main)?;
            pins.extend(local_directory(&admin)?);
            let (mut refs, tip) = branch(main, &admin)?;
            pins.append(&mut refs);
            if names.contains(&tip) {
                return Err("same writer".into());
            }
            names.push(tip.clone());
            let mut lock = tip.as_os_str().to_owned();
            lock.push(".lock");
            ref_locks.push(PathBuf::from(lock));
            let mut reference = open(&tip, false)?;
            if links(&reference)? != 1 || reference.metadata()?.len() > 64 {
                return Err("invalid tip".into());
            }
            let mut sha = String::new();
            std::io::Read::read_to_string(&mut std::io::Read::take(&mut reference, 64), &mut sha)?;
            let sha = sha.trim_end();
            if sha.len() != 40
                || !sha.bytes().all(|v| v.is_ascii_hexdigit())
                || sha.bytes().all(|v| v == b'0')
            {
                return Err("unsupported tip".into());
            }
            binding.update(sha);
            pins.push(reference);
            let index = open(&admin.join("index"), false)?;
            if links(&index)? != 1 {
                return Err("shared index".into());
            }
            let layout = local_git::untracked(&index, ".git", ".gitmodules")?;
            binding.update(layout);
            let revision = (sha.to_owned(), layout);
            if common
                .replace(revision.clone())
                .is_some_and(|c| c != revision)
            {
                return Err("different revisions".into());
            }
            pins.push(index);
            for path in [
                root.join(".git"),
                admin.join("gitdir"),
                admin.join("commondir"),
                admin.join("HEAD"),
            ] {
                let file = open(&path, false)?;
                if links(&file)? != 1 {
                    return Err("shared marker".into());
                }
                let expected = if path == root.join(".git") {
                    format!("gitdir: {}", admin.display())
                } else if path == admin.join("HEAD") {
                    format!("ref: {}", tip.strip_prefix(main.join(".git"))?.display())
                } else if path == admin.join("gitdir") {
                    root.join(".git").display().to_string()
                } else {
                    r"..\..".to_string()
                };
                let mut value = String::new();
                std::io::Read::read_to_string(&mut std::io::Read::take(&file, 4097), &mut value)?;
                if value.len() > 4096
                    || value.trim_end().replace('/', "\\") != expected.replace(r"\\?\", "")
                {
                    return Err("registration changed".into());
                }
                binding.update(value.as_bytes());
                binding.update(id(&file)?);
                pins.push(file);
            }
            locks.push(admin);
        }
        let pair = Self {
            _pins: pins,
            locks,
            ref_locks,
            binding: binding.finalize().into(),
            state: state.to_owned(),
            roots: [a.into(), b.into(), main.clone()],
        };
        pair.check()?;
        Ok(pair)
    }
    pub(crate) fn check(&self) -> Result<()> {
        if self.ref_locks.iter().any(|lock| !absent(lock)) {
            return Err("busy ref".into());
        }
        for repo in &self.locks {
            for lock in [
                "locked",
                "index.lock",
                "HEAD.lock",
                "MERGE_HEAD",
                "rebase-apply",
                "rebase-merge",
                "modules",
                "CHERRY_PICK_HEAD",
            ] {
                if !absent(&repo.join(lock)) {
                    return Err("busy checkout".into());
                }
            }
        }
        Ok(())
    }
    pub(crate) fn review(&self, state: &Path) -> Result<()> {
        if state.canonicalize()? != self.state.canonicalize()? {
            return Err("changed state".into());
        }
        for path in &self.roots[..2] {
            check_scope(state, path, &self.roots[2])?
        }
        self.check()
    }
}

/// Count logical bytes only. Do not follow links or grant removal authority.
pub fn tree_usage(
    root: &Path,
    main: &Path,
    dir: &Path,
    live: &dyn Fn() -> bool,
) -> Result<(u64, bool)> {
    let _pins = local_directory(root)?;
    let _repo = local_directory(main)?;
    let root = root.canonicalize()?;
    let main = main.canonicalize()?;
    git_dir(&root, &main)?;
    let excluded = cleanup::exclusions(dir)?
        .into_iter()
        .chain([dir.canonicalize()?])
        .map(|e| PathBuf::from(e.to_string_lossy().to_lowercase()))
        .collect::<Vec<_>>();
    fn visit(
        path: &Path,
        excluded: &[PathBuf],
        live: &dyn Fn() -> bool,
        depth: u32,
    ) -> Result<(u64, bool)> {
        use std::os::windows::fs::MetadataExt;
        if !live() {
            return Err("cancelled".into());
        }
        if depth > 96 {
            return Ok((0, true));
        }
        let folded = PathBuf::from(path.to_string_lossy().to_lowercase());
        if excluded.iter().any(|e| folded.starts_with(e)) {
            return Ok((0, true));
        }
        let Ok(_pin) = open(path, true) else {
            return Ok((0, true));
        };
        let Ok(items) = fs::read_dir(path) else {
            return Ok((0, true));
        };
        let mut bytes = 0u64;
        let mut partial = false;
        for item in items {
            let Ok(item) = item else {
                partial = true;
                continue;
            };
            let Ok(m) = item.metadata() else {
                partial = true;
                continue;
            };
            if m.file_attributes() & 0x400 != 0 || private(&item.file_name().to_string_lossy()) {
                partial = true;
                continue;
            }
            if m.is_dir() {
                let (size, skipped) = visit(&item.path(), excluded, live, depth + 1)?;
                bytes = bytes.saturating_add(size);
                partial |= skipped
            } else {
                bytes = bytes.saturating_add(m.len())
            }
        }
        Ok((bytes, partial))
    }
    visit(&root, &excluded, live, 0)
}
