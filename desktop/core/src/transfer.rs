//! Host-only copies into a dedicated staging directory. No live switch entry point.
mod queue;
use crate::{
    Result,
    scan::{links, local_directory, open, private},
    store::control,
};
pub(crate) use queue::single_stream;
pub use queue::{CopyPreview, CopyReceipt, CopyRoots};
use rusqlite::params;
use sha2::{Digest, Sha256};
#[cfg(test)]
use std::os::windows::fs::OpenOptionsExt;
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io,
    os::windows::{ffi::OsStrExt, fs::MetadataExt, io::AsRawHandle},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};
#[cfg(test)]
use tempfile::TempDir;
use windows_sys::Win32::Storage::FileSystem::*;
#[cfg(test)]
use windows_sys::Win32::System::{
    IO::DeviceIoControl, Ioctl::FSCTL_SET_REPARSE_POINT, SystemServices::IO_REPARSE_TAG_MOUNT_POINT,
};

fn wide(p: &Path) -> Vec<u16> {
    p.as_os_str().encode_wide().chain([0]).collect()
}
trait Stopped: Sync {
    fn stopped(&self) -> bool;
}
#[cfg(test)]
impl Stopped for AtomicBool {
    fn stopped(&self) -> bool {
        self.load(Ordering::Acquire)
    }
}
unsafe extern "system" fn progress<T: Stopped>(
    _: *const COPYFILE2_MESSAGE,
    ctx: *const std::ffi::c_void,
) -> i32 {
    let cancelled = unsafe { &*ctx.cast::<T>() };
    if cancelled.stopped() {
        COPYFILE2_PROGRESS_CANCEL
    } else {
        COPYFILE2_PROGRESS_CONTINUE
    }
}
fn copy<T: Stopped>(from: &Path, to: &Path, cancel: &T) -> Result<()> {
    let cfg = COPYFILE2_EXTENDED_PARAMETERS {
        dwSize: std::mem::size_of::<COPYFILE2_EXTENDED_PARAMETERS>() as u32,
        dwCopyFlags: COPY_FILE_FAIL_IF_EXISTS | COPY_FILE_NO_OFFLOAD,
        pProgressRoutine: Some(progress::<T>),
        pvCallbackContext: std::ptr::from_ref(cancel).cast_mut().cast(),
        ..Default::default()
    };
    let hr = unsafe { CopyFile2(wide(from).as_ptr(), wide(to).as_ptr(), &cfg) };
    if hr < 0 {
        return Err(format!("CopyFile2 failed ({hr:#x})").into());
    }
    Ok(())
}

// The source of a junction must be a new, empty directory. Use a mount-point
// reparse buffer directly; no command interpreter or fallback with more rights.
#[cfg(test)]
pub(crate) fn junction(path: &Path, target: &Path) -> Result<()> {
    let canonical = fs::canonicalize(target)?;
    let display = canonical
        .to_str()
        .ok_or("non-unicode")?
        .strip_prefix(r"\\?\")
        .ok_or("expected local target")?;
    if display.as_bytes().get(1) != Some(&b':') {
        return Err("only local fixture".into());
    }
    let nt: Vec<_> = format!(r"\??\{display}").encode_utf16().collect();
    let label: Vec<_> = display.encode_utf16().collect();
    let total = 8 + 2 * (nt.len() + label.len() + 2);
    if total > 16376 {
        return Err("target too long".into());
    }
    let mut buffer = IO_REPARSE_TAG_MOUNT_POINT.to_le_bytes().to_vec();
    for word in [
        total,
        0,
        0,
        nt.len() * 2,
        (nt.len() + 1) * 2,
        label.len() * 2,
    ] {
        buffer.extend_from_slice(&(word as u16).to_le_bytes())
    }
    for word in nt.into_iter().chain([0]).chain(label).chain([0]) {
        buffer.extend_from_slice(&word.to_le_bytes())
    }
    fs::create_dir(path)?;
    let dir = File::options()
        .write(true)
        .share_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)?;
    let mut written = 0;
    if unsafe {
        DeviceIoControl(
            dir.as_raw_handle(),
            FSCTL_SET_REPARSE_POINT,
            buffer.as_ptr().cast(),
            buffer.len() as u32,
            std::ptr::null_mut(),
            0,
            &mut written,
            std::ptr::null_mut(),
        )
    } == 0
    {
        return Err(io::Error::last_os_error().into());
    }
    drop(dir);
    if fs::canonicalize(path)? != canonical {
        return Err("junction verification".into());
    }
    Ok(())
}

#[derive(PartialEq, Debug, Clone)]
struct Proof {
    link_count: u32,
    identity: [u8; 16],
    modified: u64,
    digest: Option<[u8; 32]>,
}
type Manifest = BTreeMap<PathBuf, Proof>;
#[cfg(test)]
fn tree(root: &Path) -> Result<Manifest> {
    checked_tree(root, &AtomicBool::new(false))
}
#[cfg(test)]
fn checked_tree(root: &Path, cancel: &impl Stopped) -> Result<Manifest> {
    tree_manifest(root, cancel, None, CacheScope::Off)
}
#[derive(Clone, Copy)]
enum CacheScope<'a> {
    Off,
    Source(Option<&'a crate::review::SharedStore>),
    Destination,
}
impl CacheScope<'_> {
    fn enabled(self, cache: bool) -> Self {
        if cache { self } else { Self::Off }
    }
}
fn tree_manifest(
    root: &Path,
    cancel: &impl Stopped,
    pair: Option<&crate::review::CheckoutPair>,
    scope: CacheScope,
) -> Result<Manifest> {
    if let Some(pair) = pair {
        pair.check()?;
    }
    fn visit(
        root: &Path,
        rel: &Path,
        out: &mut Manifest,
        cancel: &impl Stopped,
        linked: bool,
        scope: CacheScope,
    ) -> Result<()> {
        if rel.components().count() > 128 {
            return Err("too deep".into());
        }
        let dir = root.join(rel);
        let _pin = open(&dir, true)?;
        for e in fs::read_dir(&dir)? {
            if cancel.stopped() || out.len() >= 8192 {
                return Err("cancelled or too many items".into());
            }
            let e = e?;
            let name = e.file_name();
            let s = name.to_str().ok_or("unrepresentable")?;
            if linked && rel.as_os_str().is_empty() && s == ".git" {
                continue;
            }
            if linked && s.eq_ignore_ascii_case(".gitmodules") {
                return Err("submodule".into());
            }
            let p = rel.join(&name);
            let cache = !matches!(scope, CacheScope::Off);
            let uv = cache && p == Path::new("sdists-v11/.git");
            let index = cache && p == Path::new("v11/index.db");
            if (private(s) && !uv)
                || s.contains(':')
                || s.ends_with(['.', ' '])
                || matches!(
                    s.to_ascii_lowercase().as_str(),
                    "inputs" | "outputs" | "documents" | "windows" | "snapshots" | "blobs"
                )
                || (!index
                    && matches!(
                        p.extension()
                            .and_then(|v| v.to_str())
                            .unwrap_or("")
                            .to_ascii_lowercase()
                            .as_str(),
                        "sqlite" | "sqlite3" | "db" | "sys" | "vhdx"
                    ))
            {
                return Err("protected path".into());
            }
            let m = e.metadata()?;
            // pnpm records consumers using directory symlinks. Never follow,
            // copy or recreate them. Reject every link at the destination.
            if matches!(scope, CacheScope::Source(_))
                && rel == Path::new("v11/projects")
                && s.len() == 32
                && s.bytes().all(|v| v.is_ascii_hexdigit())
                && m.file_type().is_symlink()
                && m.file_attributes() & FILE_ATTRIBUTE_DIRECTORY != 0
                && fs::symlink_metadata(root.join("v11/index.db"))?.is_file()
            {
                continue;
            }
            if m.file_attributes()
                & (FILE_ATTRIBUTE_REPARSE_POINT
                    | FILE_ATTRIBUTE_OFFLINE
                    | FILE_ATTRIBUTE_RECALL_ON_OPEN
                    | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS
                    | FILE_ATTRIBUTE_ENCRYPTED
                    | FILE_ATTRIBUTE_SYSTEM)
                != 0
            {
                return Err("unsupported attribute".into());
            }
            let mut f = if linked && !m.is_dir() {
                crate::review::checkout_file(&e.path())?
            } else {
                open(&e.path(), m.is_dir())?
            };
            let mut info = FILE_ID_INFO::default();
            if unsafe {
                GetFileInformationByHandleEx(
                    f.as_raw_handle(),
                    FileIdInfo,
                    std::ptr::from_mut(&mut info).cast(),
                    std::mem::size_of_val(&info) as u32,
                )
            } == 0
            {
                return Err(io::Error::last_os_error().into());
            }
            if uv && (m.is_dir() || f.metadata()?.len() != 0) {
                return Err("invalid uv guard".into());
            }
            if index {
                queue::verify_index(&e.path(), &f)?;
            }
            let link_count = if m.is_dir() { 1 } else { links(&f)? };
            let digest = if m.is_dir() {
                visit(root, &p, out, cancel, linked, scope)?;
                None
            } else {
                let _alias = if link_count != 1 {
                    let CacheScope::Source(Some(store)) = scope else {
                        return Err("shared file".into());
                    };
                    if !p.starts_with("archive-v0") && !p.starts_with("v11/files") {
                        return Err("unexpected shared metadata".into());
                    }
                    Some(store.pin_consumers(&f, link_count)?)
                } else {
                    None
                };
                let mut sha = Sha256::new();
                queue::single_stream(&e.path())?;
                let mut buf = vec![0; 65536];
                loop {
                    if cancel.stopped() {
                        return Err("cancelled".into());
                    }
                    let n = io::Read::read(&mut f, &mut buf)?;
                    if n == 0 {
                        break;
                    }
                    sha.update(&buf[..n]);
                }
                Some(sha.finalize().into())
            };
            // Parent enumeration can lag the pinned object's timestamps on NTFS.
            out.insert(
                p,
                Proof {
                    link_count,
                    identity: info.FileId.Identifier,
                    modified: f.metadata()?.last_write_time(),
                    digest,
                },
            );
        }
        Ok(())
    }
    let mut out = Manifest::new();
    visit(root, Path::new(""), &mut out, cancel, pair.is_some(), scope)?;
    Ok(out)
}
fn same_data(left: &Manifest, right: &Manifest) -> bool {
    left.len() == right.len()
        && left
            .iter()
            .all(|(p, a)| right.get(p).is_some_and(|b| a.digest == b.digest))
}
// Revalidate the actual open file before transfer and again before a
// destination receipt. Never substitute a digest from the preview.
fn verified_copy_file(
    path: &Path,
    proof: &Proof,
    source: bool,
    cancel: &impl Stopped,
) -> Result<(File, [u8; 32])> {
    let mut f = open(path, false)?;
    let meta = f.metadata()?;
    if links(&f)? != if source { proof.link_count } else { 1 }
        || meta.file_attributes() & (FILE_ATTRIBUTE_ENCRYPTED | FILE_ATTRIBUTE_SYSTEM) != 0
    {
        return Err("unsupported copy source".into());
    }
    queue::single_stream(path)?;
    if source {
        let mut id = FILE_ID_INFO::default();
        if unsafe {
            GetFileInformationByHandleEx(
                f.as_raw_handle(),
                FileIdInfo,
                std::ptr::from_mut(&mut id).cast(),
                size_of_val(&id) as u32,
            )
        } == 0
            || id.FileId.Identifier != proof.identity
            || meta.last_write_time() != proof.modified
        {
            return Err("copy source changed".into());
        }
    }
    let mut digest = Sha256::new();
    let mut buffer = [0; 65536];
    loop {
        if cancel.stopped() {
            return Err("cancelled".into());
        }
        let n = io::Read::read(&mut f, &mut buffer)?;
        if n == 0 {
            break;
        }
        digest.update(&buffer[..n]);
    }
    let digest: [u8; 32] = digest.finalize().into();
    if Some(digest) != proof.digest {
        return Err("copy digest mismatch".into());
    }
    Ok((f, digest))
}
#[cfg(test)]
mod rehearsal {
    use super::*;
    struct Plan {
        a: TempDir,
        b: TempDir,
        original: Manifest,
    }
    impl Plan {
        fn new() -> Result<Self> {
            let a = tempfile::tempdir()?;
            let b = tempfile::tempdir_in(
                std::env::var_os("WITCHUP_TEST_SECOND_VOLUME")
                    .map(PathBuf::from)
                    .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target"))
                    .canonicalize()?,
            )?;
            let volume = |path: &Path| -> Result<u64> {
                let f = open(path, true)?;
                let mut id = FILE_ID_INFO::default();
                if unsafe {
                    GetFileInformationByHandleEx(
                        f.as_raw_handle(),
                        FileIdInfo,
                        std::ptr::from_mut(&mut id).cast(),
                        std::mem::size_of_val(&id) as u32,
                    )
                } == 0
                {
                    return Err(io::Error::last_os_error().into());
                }
                Ok(id.VolumeSerialNumber)
            };
            if volume(a.path())? == volume(b.path())? {
                return Err("requires separate test volumes".into());
            }
            let cache = a.path().join("cache");
            fs::create_dir_all(cache.join("nested"))?;
            fs::create_dir(cache.join("empty"))?;
            fs::write(cache.join("nested").join("片段"), vec![17; 1024 * 1024])?;
            fs::write(cache.join("second"), b"second")?;
            let original = tree(&cache)?;
            Ok(Self { a, b, original })
        }
        fn source(&self) -> PathBuf {
            self.a.path().join("cache")
        }
        fn dest(&self) -> PathBuf {
            self.b.path().join("copy")
        }
        fn backup(&self) -> PathBuf {
            self.a.path().join("backup")
        }
        fn verify_roots(&self) -> Result<()> {
            for (root, p) in [(&self.a, self.source()), (&self.b, self.dest())] {
                if p.canonicalize()?.parent() != Some(root.path().canonicalize()?.as_path()) {
                    return Err("outside test volume".into());
                }
            }
            if fs::symlink_metadata(self.backup()).is_ok() {
                return Err("backup collision".into());
            }
            Ok(())
        }
        fn run(
            &self,
            cancel: &AtomicBool,
            mut after: impl FnMut(usize),
            interrupt: bool,
        ) -> Result<()> {
            let db = control(self.a.path())?;
            db.execute_batch("CREATE TABLE IF NOT EXISTS operations(id INTEGER PRIMARY KEY,phase TEXT,source TEXT,target TEXT,recovery TEXT,version INTEGER);
        CREATE TABLE IF NOT EXISTS copied(path TEXT PRIMARY KEY,digest BLOB);
        CREATE TABLE IF NOT EXISTS preimage(path TEXT PRIMARY KEY,identity BLOB,modified INTEGER,digest BLOB)")?;
            let (src, dst, bak) = (self.source(), self.dest(), self.backup());
            let tx = db.unchecked_transaction()?;
            tx.execute(
                "INSERT INTO operations VALUES(1,'intent',?,?,?,1)",
                params![src.to_str(), dst.to_str(), bak.to_str()],
            )?;
            for (path, p) in &self.original {
                tx.execute(
                    "INSERT INTO preimage VALUES(?,?,?,?)",
                    params![
                        path.to_str().ok_or("unsupported")?,
                        p.identity.as_slice(),
                        p.modified,
                        p.digest.as_ref().map(|d| d.as_slice())
                    ],
                )?;
            }
            tx.commit()?;
            if tree(&src)? != self.original {
                return Err("preview expired".into());
            }
            fs::create_dir(&dst)?;
            self.verify_roots()?;
            let mut count = 0;
            for (name, proof) in &self.original {
                if cancel.load(Ordering::Acquire) {
                    return Err("cancelled".into());
                }
                let (from, to) = (src.join(name), dst.join(name));
                if proof.digest.is_none() {
                    fs::create_dir(to)?;
                    continue;
                }
                let _source_parents = local_directory(from.parent().ok_or("source parent")?)?;
                let _dest_parents = local_directory(to.parent().ok_or("destination parent")?)?;
                let (_pin, _) = verified_copy_file(&from, proof, true, cancel)?;
                copy(&from, &to, cancel)?;
                let (_target, observed) = verified_copy_file(&to, proof, false, cancel)?;
                db.execute(
                    "INSERT INTO copied VALUES(?,?)",
                    params![name.to_str(), observed.as_slice()],
                )?;
                drop((_target, _pin));
                count += 1;
                after(count);
            }
            if cancel.load(Ordering::Acquire)
                || !same_data(&self.original, &tree(&dst)?)
                || tree(&src)? != self.original
            {
                return Err("no switch".into());
            }
            self.verify_roots()?;
            db.execute("UPDATE operations SET phase='prepared'", [])?;
            fs::rename(&src, &bak)?;
            if interrupt {
                return Err("interrupted before receipt".into());
            }
            if tree(&bak)? != self.original || cancel.load(Ordering::Acquire) {
                return Err("preserve backup".into());
            }
            junction(&src, &dst)?;
            db.execute("UPDATE operations SET phase='linked'", [])?;
            Ok(())
        }
        fn reopen(a: TempDir, b: TempDir) -> Result<Self> {
            let db = control(a.path())?;
            let mut stmt = db.prepare("SELECT path,identity,modified,digest FROM preimage")?;
            let mut original = Manifest::new();
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                original.insert(
                    PathBuf::from(row.get::<_, String>(0)?),
                    Proof {
                        link_count: 1,
                        identity: row.get(1)?,
                        modified: row.get(2)?,
                        digest: row.get(3)?,
                    },
                );
            }
            let plan = Self { a, b, original };
            let verified:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM operations WHERE id=1 AND version=1 AND phase IN ('prepared','linked') AND source=? AND target=? AND recovery=?
         AND NOT EXISTS(SELECT path,digest FROM preimage WHERE digest IS NOT NULL EXCEPT SELECT path,digest FROM copied)
         AND NOT EXISTS(SELECT path,digest FROM copied EXCEPT SELECT path,digest FROM preimage WHERE digest IS NOT NULL))",params![plan.source().to_str(),plan.dest().to_str(),plan.backup().to_str()],|r|r.get(0))?;
            if !verified || plan.original.is_empty() {
                return Err("reconcile manually".into());
            }
            Ok(plan)
        }
        fn restore(&self) -> Result<()> {
            let (src, dst, bak) = (self.source(), self.dest(), self.backup());
            if dst.canonicalize()?.parent() != Some(self.b.path().canonicalize()?.as_path())
                || bak.canonicalize()?.parent() != Some(self.a.path().canonicalize()?.as_path())
                || tree(&bak)? != self.original
                || !same_data(&self.original, &tree(&dst)?)
            {
                return Err("unknown side effects".into());
            }
            if let Ok(m) = fs::symlink_metadata(&src) {
                if m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0
                    || src.canonicalize()? != dst.canonicalize()?
                {
                    return Err("conflict".into());
                }
                fs::remove_dir(&src)?; // Only the verified fixture junction, never its target.
            }
            fs::rename(&bak, &src)?;
            assert_eq!(tree(&src)?, self.original);
            control(self.a.path())?.execute("UPDATE operations SET phase='restored'", [])?;
            Ok(())
        }
    }

    #[test]
    fn refuse_changed_second_source_before_copy() -> Result<()> {
        let plan = Plan::new()?;
        let source = plan.source().join("second");
        let result = plan.run(
            &AtomicBool::new(false),
            |n| {
                if n == 1 {
                    fs::write(&source, b"edited").unwrap()
                }
            },
            false,
        );
        assert!(matches!(
            result.unwrap_err().to_string().as_str(),
            "copy source changed" | "copy digest mismatch"
        ));
        assert!(!plan.dest().join("second").exists() && !plan.backup().exists());
        assert_eq!(fs::read(source)?, b"edited");
        let db = control(plan.a.path())?;
        assert_eq!(
            db.query_row("SELECT count(*) FROM copied", [], |row| row
                .get::<_, usize>(0))?,
            1
        );
        Ok(())
    }
    #[test]
    fn no_receipt_for_corrupt_destination_or_cancelled_check() -> Result<()> {
        let plan = Plan::new()?;
        let proof = &plan.original[Path::new("second")];
        let path = plan.b.path().join("test");
        fs::write(&path, b"edited")?;
        assert!(verified_copy_file(&path, proof, false, &AtomicBool::new(false)).is_err());
        fs::write(&path, b"second")?;
        assert!(verified_copy_file(&path, proof, false, &AtomicBool::new(true)).is_err());
        Ok(())
    }
    #[test]
    fn copy_switch_and_restore() -> Result<()> {
        for interrupt in [false, true] {
            let plan = Plan::new()?;
            let start = std::time::Instant::now();
            let done = plan.run(&AtomicBool::new(false), |_| {}, interrupt);
            if interrupt {
                assert_eq!(done.unwrap_err().to_string(), "interrupted before receipt");
                assert!(!plan.source().exists())
            } else {
                done?;
                assert_eq!(plan.source().canonicalize()?, plan.dest().canonicalize()?);
            }
            println!("CopyFile2, hashes, switch checkpoint {:?}", start.elapsed());
            assert!(plan.run(&AtomicBool::new(false), |_| {}, false).is_err());
            let plan = Plan::reopen(plan.a, plan.b)?;
            plan.restore()?;
            assert!(plan.dest().exists());
        }
        Ok(())
    }
    #[test]
    fn mismatched_receipt_never_replays() -> Result<()> {
        let plan = Plan::new()?;
        assert!(plan.run(&AtomicBool::new(false), |_| {}, true).is_err());
        assert!(plan.backup().exists());
        control(plan.a.path())?.execute("UPDATE copied SET digest=zeroblob(32)", [])?;
        assert!(Plan::reopen(plan.a, plan.b).is_err());
        Ok(())
    }

    #[test]
    fn changes_and_occupancy_keep_original() -> Result<()> {
        for cause in [
            "cancel",
            "changed",
            "collision",
            "occupied",
            "secret",
            "link",
            "tamper",
        ] {
            let plan = Plan::new()?;
            let src = plan.source();
            let dst = plan.dest();
            let cancel = AtomicBool::new(false);
            let mut lock = None;
            match cause {
                "collision" => fs::create_dir(&dst)?,
                "occupied" => {
                    lock = Some(
                        File::options()
                            .read(true)
                            .share_mode(0)
                            .open(src.join("second"))?,
                    )
                }
                "secret" => fs::write(src.join(".env"), "synthetic")?,
                "link" => fs::hard_link(src.join("second"), src.join("extra"))?,
                _ => (),
            }
            let result = plan.run(
                &cancel,
                |n| {
                    if n == 1 {
                        match cause {
                            "cancel" => cancel.store(true, Ordering::Release),
                            "changed" => fs::write(src.join("late"), b"new").unwrap(),
                            "tamper" => {
                                fs::write(dst.join("nested").join("片段"), b"changed").unwrap()
                            }
                            _ => (),
                        }
                    }
                },
                false,
            );
            drop(lock);
            let message = result.unwrap_err().to_string();
            println!("{cause}: {message}");
            if matches!(cause, "cancel" | "changed" | "tamper") {
                assert!(
                    matches!(message.as_str(), "cancelled" | "no switch"),
                    "{cause}"
                );
            }
            assert!(!plan.backup().exists());
            assert_eq!(fs::read(src.join("second"))?, b"second");
        }
        Ok(())
    }

    fn preview(plan: &Plan, stop: &AtomicBool) -> Result<CopyPreview> {
        CopyPreview::inspect(CopyRoots::select(&plan.source(), &plan.dest(), &[])?, stop)
    }
    #[test]
    fn resume_after_copy_intent_and_cancel() -> Result<()> {
        let plan = Plan::new()?;
        let state = plan.a.path();
        fs::create_dir(plan.dest())?;
        let stop = AtomicBool::new(false);
        let first = preview(&plan, &stop)?;
        assert_eq!((first.files, first.bytes), (2, 1048582));
        assert!(
            first
                .stage(state, &stop, |_| stop.store(true, Ordering::Release))
                .is_err()
        );
        stop.store(false, Ordering::Release);
        let first_path = plan.dest().join("nested/片段");
        assert!(first_path.exists() && !plan.dest().join("second").exists());
        let original = tree(&plan.dest())?;
        // Simulate process loss after CopyFile2, before the receipt.
        control(state)?.execute(
            "UPDATE staging_items SET phase='intent',object=NULL WHERE phase='verified'",
            [],
        )?;
        crate::recover(state)?;
        assert!(!plan.dest().join("second").exists());
        let r = preview(&plan, &stop)?.stage(state, &stop, |_| {})?;
        assert_eq!((r.copied, r.rechecked), (1, 1));
        let final_tree = tree(&plan.dest())?;
        assert_eq!(
            original[Path::new("nested/片段")],
            final_tree[Path::new("nested/片段")]
        );
        assert_eq!(tree(&plan.source())?, plan.original);
        assert!(same_data(&plan.original, &final_tree));
        let r = preview(&plan, &stop)?.stage(state, &stop, |_| {})?;
        assert_eq!((r.copied, r.rechecked), (0, 2));
        fs::rename(&first_path, plan.b.path().join("old"))?;
        fs::copy(plan.source().join("nested/片段"), &first_path)?;
        assert!(preview(&plan, &stop)?.stage(state, &stop, |_| {}).is_err());
        Ok(())
    }
    #[test]
    fn reject_occupied_or_changed_stage_and_named_streams() -> Result<()> {
        let plan = Plan::new()?;
        let state = plan.a.path();
        fs::create_dir(plan.dest())?;
        let stop = AtomicBool::new(false);
        let first = preview(&plan, &stop)?;
        fs::write(plan.dest().join("second"), b"second")?;
        assert!(first.stage(state, &stop, |_| {}).is_err());
        assert!(preview(&plan, &stop)?.stage(state, &stop, |_| {}).is_err());
        assert!(!plan.dest().join("nested").exists());
        fs::write(plan.source().join("second:private"), b"unapproved")?;
        assert!(preview(&plan, &stop).is_err());
        Ok(())
    }
    #[test]
    fn no_staging_after_revoke_or_source_edit() -> Result<()> {
        let plan = Plan::new()?;
        let stop = AtomicBool::new(false);
        fs::create_dir(plan.dest())?;
        let roots = CopyRoots::select(&plan.source(), &plan.dest(), &[])?;
        let first = CopyPreview::inspect(roots.clone(), &stop)?;
        roots.revoke();
        assert!(first.stage(plan.a.path(), &stop, |_| {}).is_err());
        let next = preview(&plan, &stop)?;
        fs::write(plan.source().join("second"), b"change")?;
        assert!(next.stage(plan.a.path(), &stop, |_| {}).is_err());
        assert!(tree(&plan.dest())?.is_empty());
        Ok(())
    }

    #[test]
    fn revoked_copy_grant_stops_before_next_item() -> Result<()> {
        let plan = Plan::new()?;
        let stop = AtomicBool::new(false);
        fs::create_dir(plan.dest())?;
        let excluded = plan.source().join("nested");
        let refused = CopyRoots::select(&plan.source(), &plan.dest(), &[excluded])?;
        assert!(CopyPreview::inspect(refused, &stop).is_err());
        let roots = CopyRoots::select(&plan.source(), &plan.dest(), &[])?;
        let action = CopyPreview::inspect(roots.clone(), &stop)?;
        assert!(
            action
                .stage(plan.a.path(), &stop, |_| roots.revoke())
                .is_err()
        );
        assert!(!plan.dest().join("second").exists());
        assert_eq!(tree(&plan.source())?, plan.original);
        Ok(())
    }
}
