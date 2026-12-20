use sha2::{Digest, Sha256};
use std::fs;
use witchup_core::{Grant, Image, Result, history, page, recover, scan};
fn image() -> Image {
    let path = std::env::current_exe()
        .unwrap()
        .ancestors()
        .find(|p| p.ends_with("debug") || p.ends_with("release"))
        .unwrap()
        .join("witchup-file-worker.exe");
    let digest = Sha256::digest(fs::read(&path).expect("build witchup-file-worker first")).into();
    Image { path, digest }
}
#[test]
fn same_size_changes_require_two_real_digests() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let sample = tempfile::tempdir()?;
    let root = sample.path();
    let state = dir.path();
    let image = image();
    let run = |hash| scan(state, &image, &Grant::local(root, &[], hash)?, |_| {});
    for name in ["changed", "stable", "protected.db", "shared"] {
        fs::write(root.join(name), b"old")?;
    }
    fs::hard_link(root.join("shared"), root.join("alias"))?;
    assert!(run(true)?.change.is_none());
    for name in ["changed", "protected.db", "shared"] {
        fs::write(root.join(name), b"new")?;
    }
    let delta = run(true)?.change.unwrap();
    let same = delta.same_size.as_ref().unwrap();
    assert_eq!(
        (delta.resized, delta.delta, same.changed, same.unverified),
        (0, 0, 1, 3)
    );
    recover(state)?;
    assert_eq!(history(state)?[0].change.as_ref(), Some(&delta));
    for hash in [false, true] {
        let next = run(hash)?.change.unwrap().same_size.unwrap();
        assert_eq!((next.changed, next.unverified), (0, 5));
    }
    Ok(())
}
#[test]
fn av03_av40_snapshot() -> Result<()> {
    let state = tempfile::tempdir()?;
    let dir = state.path();
    let sample = tempfile::tempdir()?;
    let root = sample.path();
    fs::create_dir(root.join(".codex"))?;
    fs::create_dir(root.join("private"))?;
    for protected in [".codex", "private"] {
        fs::write(root.join(protected).join("unique-marker"), b"never")?;
    }
    fs::write(root.join(".env"), b"never")?;
    fs::write(root.join("first"), b"same")?;
    fs::write(root.join("second"), b"same")?;
    fs::create_dir(root.join("空目录"))?;
    let deep = (0..10).fold(root.to_path_buf(), |p, _| p.join("数据".repeat(15)));
    fs::create_dir_all(&deep)?;
    fs::write(deep.join("一.db"), b"base")?;
    for i in 0..55 {
        fs::write(root.join(format!("row-{i}")), i.to_string())?
    }
    let grant = || Grant::local(root, &[root.join("private")], true);
    assert!(Grant::local(&root.join(".codex"), &[], true).is_err());
    recover(dir)?;
    let image = image();
    let first = scan(dir, &image, &grant()?, |_| {})?;
    assert!(first.change.is_none());
    assert_eq!((first.files, first.excluded), (58, 3));
    assert_eq!(page(dir, first.id, "", 0)?.len(), 51);
    assert_eq!(page(dir, first.id, "", 50)?.len(), 8);
    assert!(page(dir, first.id, "unique-marker", 0)?.is_empty());
    assert!(page(dir, first.id, "first", 0)?[0].duplicate);
    assert_eq!(page(dir, first.id, ".db", 0)?[0].category, "protected");
    let g = grant()?;
    fs::write(root.join("new"), b"new")?;
    assert!(
        scan(dir, &image, &g, |p| if p.files == 32 {
            g.revoke()
        })
        .is_err()
    );
    assert_eq!(history(dir)?[0].status, "cancelled");
    assert!(page(dir, first.id, "new", 0)?.is_empty());
    let before = history(dir)?.len();
    assert!(scan(dir, &image, &g, |_| {}).is_err());
    assert_eq!(history(dir)?.len(), before);
    let second = scan(dir, &image, &grant()?, |_| {})?;
    assert_eq!(second.change.as_ref().unwrap().added, 1);
    assert_eq!(second.change.as_ref().unwrap().delta, 3);
    assert_eq!(second.files, 59);
    assert!(page(dir, first.id, "", 0).is_err());
    let bytes = fs::read(dir.join("inventory.db"))?;
    assert!(!bytes.windows(13).any(|s| s == b"unique-marker"));
    fs::remove_file(dir.join("inventory.db"))?;
    recover(dir)?;
    assert_eq!(history(dir)?.len(), 3);
    assert!(page(dir, second.id, "", 0).is_err());
    let rebuilt = scan(dir, &image, &grant()?, |_| {})?;
    assert_eq!(rebuilt.files, 59);
    assert!(rebuilt.change.is_none());
    fs::remove_file(root.join("new"))?;
    fs::write(root.join("first"), b"x")?;
    let next = scan(dir, &image, &grant()?, |_| {})?.change.unwrap();
    assert_eq!(
        (next.added, next.removed, next.resized, next.delta),
        (0, 1, 1, -6)
    );
    assert_eq!(history(dir)?[0].change.as_ref(), Some(&next));
    Ok(())
}

#[test]
fn reconcile_changes_only_inside_the_grant() -> Result<()> {
    let state = tempfile::tempdir()?;
    let sample = tempfile::tempdir()?;
    let root = sample.path();
    for dir in ["changed", "stable", ".codex", "ignored"] {
        fs::create_dir(root.join(dir))?;
        fs::write(root.join(dir).join("item"), b"before")?;
    }
    let grant = Grant::local(root, &[root.join("ignored")], true)?;
    let mut first = None;
    let mut changed = false;
    let end = witchup_core::scan_reconciled(state.path(), &image(), &grant, |s| {
        if *first.get_or_insert(s.id) != s.id && !changed {
            fs::write(root.join("changed/item"), b"after!").unwrap();
            changed = true;
        }
    })?;
    eprintln!(
        "checked={} reused={} files={}",
        end.usn_checked, end.reused, end.files
    );
    assert_eq!((end.files, end.excluded), (2, 2));
    assert_eq!(end.change.unwrap().same_size.unwrap().changed, 1);
    assert_eq!((end.usn_checked, end.reused), (2, 1));
    recover(state.path())?;
    assert_eq!(history(state.path())?[0].reused, 1);
    let start = first.unwrap() + 2;
    assert!(
        witchup_core::scan_reconciled(state.path(), &image(), &grant, |s| {
            if s.id > start {
                grant.revoke()
            }
        })
        .is_err()
    );
    assert_eq!(history(state.path())?[0].status, "cancelled");
    Ok(())
}
#[test]
fn offline_entry_does_not_replace_checkpoint() -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::*;
    let state = tempfile::tempdir()?;
    let sample = tempfile::tempdir()?;
    let item = sample.path().join("sample");
    fs::write(&item, b"contents")?;
    fs::write(sample.path().join("online"), b"keep")?;
    let run = || {
        scan(
            state.path(),
            &image(),
            &Grant::local(sample.path(), &[], true)?,
            |_| {},
        )
    };
    let baseline = run()?;
    let wide: Vec<_> = item.as_os_str().encode_wide().chain([0]).collect();
    assert_ne!(
        unsafe { SetFileAttributesW(wide.as_ptr(), FILE_ATTRIBUTE_OFFLINE) },
        0
    );
    let result = run();
    assert_ne!(
        unsafe { SetFileAttributesW(wide.as_ptr(), FILE_ATTRIBUTE_NORMAL) },
        0
    );
    let partial = result?;
    assert!(partial.change.is_none());
    assert_eq!((partial.files, partial.offline), (1, 1));
    recover(state.path())?;
    let h = history(state.path())?;
    assert_eq!((&*h[0].status, h[1].id), ("partial", baseline.id));
    assert_eq!(page(state.path(), partial.id, "", 0)?[0].path, "online");
    let delta = run()?.change.unwrap();
    assert_eq!((delta.added, delta.removed), (0, 0));
    Ok(())
}
#[test]
fn reconciliation_dispatches_only_for_misses() -> Result<()> {
    let state = tempfile::tempdir()?;
    let root = tempfile::tempdir()?;
    for n in 0..65 {
        fs::write(root.path().join(n.to_string()), b"item")?;
    }
    let dir = state.path();
    let grant = Grant::local(root.path(), &[], true)?;
    let end = witchup_core::scan_reconciled(dir, &image(), &grant, |_| {})?;
    assert_eq!((end.files, end.reused, end.bytes), (65, 65, 260));
    let c = rusqlite::Connection::open(dir.join("witchup.db"))?;
    let pid = |id: i64| {
        c.query_row("SELECT pid FROM scans WHERE id=?", [id], |r| {
            r.get::<_, Option<i64>>(0)
        })
    };
    assert!(pid(end.id - 1)?.is_some() && pid(end.id)?.is_none());
    let first = history(dir)?;
    assert_eq!(first[0].allocated, first[1].allocated);
    let mut dirty = false;
    let miss = witchup_core::scan_reconciled(dir, &image(), &grant, |s| {
        if s.id == end.id + 2 && !dirty {
            fs::write(root.path().join("0"), b"edit").unwrap();
            dirty = true;
        }
    })?;
    assert!(pid(miss.id)?.is_some());
    assert_eq!(miss.change.unwrap().same_size.unwrap().changed, 1);
    Ok(())
}
