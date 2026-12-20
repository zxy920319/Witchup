//! Host-only AC-8 rehearsal. Real Git metadata and NTFS handles in two
//! disposable repositories. Approval and the typed result are synthetic.
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{Read, Seek, Write},
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::Path,
    process::Command,
};
use windows_sys::Win32::Storage::FileSystem::*;
use witchup_core::{
    Result,
    coordinator::{Admission, Baseline, Event, Intent, Ledger},
};
use witchup_file_worker::Launch;
fn hash(b: impl AsRef<[u8]>) -> [u8; 32] {
    Sha256::digest(b).into()
}
fn git(root: &Path, args: &[&str]) -> Result<()> {
    let out = Command::new(r"C:\Program Files\Git\cmd\git.exe")
        .current_dir(root)
        .env_clear()
        .env("SYSTEMROOT", std::env::var("SYSTEMROOT")?)
        .env("HOME", root)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "NUL")
        .args([
            "-c",
            "user.name=Sample",
            "-c",
            "user.email=sample@example.invalid",
            "-c",
            "core.autocrlf=false",
            "-c",
            "core.hooksPath=NUL",
        ])
        .args(args)
        .output()?;
    if !out.status.success() {
        return Err("fixture git failed".into());
    }
    Ok(())
}
fn pin(path: &Path, dir: bool, write: bool) -> Result<File> {
    let f = File::options()
        .read(true)
        .write(write)
        .share_mode(if write { 0 } else { FILE_SHARE_READ })
        .custom_flags(
            FILE_FLAG_OPEN_REPARSE_POINT | if dir { FILE_FLAG_BACKUP_SEMANTICS } else { 0 },
        )
        .open(path)?;
    let m = f.metadata()?;
    if m.is_dir() != dir || m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err("wrong path".into());
    }
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    if unsafe { GetFileInformationByHandle(f.as_raw_handle(), &mut info) } == 0
        || (!dir && info.nNumberOfLinks != 1)
    {
        return Err("shared target".into());
    }
    Ok(f)
}
fn identity(f: &File) -> Result<[u8; 32]> {
    let mut id = FILE_ID_INFO::default();
    if unsafe {
        GetFileInformationByHandleEx(
            f.as_raw_handle(),
            FileIdInfo,
            std::ptr::from_mut(&mut id).cast(),
            size_of_val(&id) as u32,
        )
    } == 0
    {
        return Err("identity unavailable".into());
    }
    Ok(hash(
        [
            id.VolumeSerialNumber.to_le_bytes().as_slice(),
            &id.FileId.Identifier,
        ]
        .concat(),
    ))
}
fn content(mut f: &File) -> Result<[u8; 32]> {
    f.rewind()?;
    let mut b = Vec::new();
    f.take(65537).read_to_end(&mut b)?;
    if b.len() > 65536 {
        return Err("fixture too large".into());
    }
    Ok(hash(b))
}
struct Locked {
    root: File,
    _dirs: Vec<File>,
    head: File,
    config: File,
    branch: File,
    target: File,
}
impl Locked {
    fn take(p: &Path) -> Result<Self> {
        let root = pin(p, true, false)?;
        let mut dirs = Vec::new();
        for d in [".git", ".git/refs", ".git/refs/heads"] {
            dirs.push(pin(&p.join(d), true, false)?)
        }
        Ok(Self {
            root,
            _dirs: dirs,
            head: pin(&p.join(".git/refs/heads/sample"), false, false)?,
            branch: pin(&p.join(".git/HEAD"), false, false)?,
            config: pin(&p.join(".git/config"), false, false)?,
            target: pin(&p.join("counter.json"), false, true)?,
        })
    }
    fn baseline(&self) -> Result<Baseline> {
        Ok(Baseline {
            workspace: identity(&self.root)?,
            branch: content(&self.branch)?,
            head: content(&self.head)?,
            remote: content(&self.config)?,
            file: identity(&self.target)?,
            contents: content(&self.target)?,
        })
    }
}
#[test]
fn post_exit_revalidate_then_apply_once() -> Result<()> {
    for replace in [false, true] {
        let d = tempfile::tempdir()?;
        let root = d.path().join("repo");
        fs::create_dir(&root)?;
        git(&root, &["init", "--initial-branch=sample", "--template="])?;
        git(
            &root,
            &[
                "remote",
                "add",
                "origin",
                "https://example.invalid/synthetic.git",
            ],
        )?;
        let path = root.join("counter.json");
        let before = b"{\"count\":1}\n";
        let after = b"{\"count\":3}\n";
        fs::write(&path, before)?;
        git(&root, &["add", "counter.json"])?;
        git(&root, &["commit", "-m", "fixture"])?;
        let approved = Locked::take(&root)?.baseline()?;
        let k = Intent {
            device: [1; 16],
            request: [2; 16],
            execution: [3; 16],
            snapshot: [4; 16],
            workspace: approved.workspace,
            digest: hash(after),
            lease: 1,
            expires: 4_102_444_800,
        };
        let allow = || true;
        let mut db = Ledger::open(d.path())?;
        assert_eq!(db.admit(&k, true, allow)?, Admission::New);
        db.record(&k, Event::Approved, approved.fingerprint(), allow)?;
        db.receipt(&k, Launch { pid: 1, created: 1 }, hash("fixture"), allow)?;
        db.record(&k, Event::Result, k.digest, allow)?;
        db.record(&k, Event::Exited, hash("exit"), allow)?;
        drop(db);
        let mut db = Ledger::open(d.path())?;
        if replace {
            fs::rename(&path, root.join("preserved"))?;
            fs::write(&path, before)?;
        }
        let mut locks = Locked::take(&root)?;
        let current = locks.baseline()?;
        assert_eq!(current.contents, hash(before));
        assert!(
            db.prepare_change(&k, approved, current, k.digest, || false)
                .is_err()
        );
        if replace {
            assert_ne!(current.file, approved.file);
            assert!(
                db.prepare_change(&k, approved, current, k.digest, allow)
                    .is_err()
            );
            drop(locks);
            assert_eq!(fs::read(&path)?, before);
            continue;
        }
        assert!(fs::write(&path, b"unapproved").is_err());
        assert!(fs::write(root.join(".git/HEAD"), b"unapproved").is_err());
        db.prepare_change(&k, approved, current, k.digest, allow)?;
        assert!(allow() && locks.baseline()? == approved);
        locks.target.rewind()?;
        locks.target.write_all(after)?;
        locks.target.sync_all()?;
        assert_eq!(content(&locks.target)?, k.digest);
        let mut bad = k.digest;
        bad[0] ^= 1;
        assert!(db.record(&k, Event::Applied, bad, allow).is_err());
        db.record(&k, Event::Applied, k.digest, allow)?;
        drop(locks);
        git(&root, &["diff", "--check"])?;
        assert_eq!(
            db.admit(&k, true, allow)?,
            Admission::Existing("applied".into())
        );
        assert!(
            db.prepare_change(&k, approved, current, k.digest, allow)
                .is_err()
        );
        assert_eq!(fs::read(&path)?, after);
    }
    Ok(())
}
