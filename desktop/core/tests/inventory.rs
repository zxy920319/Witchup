use sha2::{Digest, Sha256};
use std::fs;
use witchup_core::{Grant, Image, Result, history, page, recover, scan};
fn image() -> Image {
    let path = std::env::current_exe()
        .unwrap()
        .ancestors()
        .find(|p| p.ends_with("debug") || p.ends_with("release"))
        .unwrap()
        .join("WuMode-File-Worker.exe");
    let digest = Sha256::digest(fs::read(&path).expect("build witchup-file-worker first")).into();
    Image { path, digest }
}
#[test]
fn space_map_uses_literal_directories_and_totals_before_pagination() -> Result<()> {
    let state = tempfile::tempdir()?;
    let root = tempfile::tempdir()?;
    let dir = state.path();
    recover(dir)?;
    let nested = root.path().join(r"数据%_\模型");
    fs::create_dir_all(&nested)?;
    fs::write(nested.join("a.gguf"), b"12345")?;
    fs::write(nested.join("b.txt"), b"123")?;
    fs::create_dir(root.path().join("数据%_2"))?;
    fs::write(root.path().join(r"数据%_2\a.gguf"), b"4")?;
    for i in 0..53 {
        fs::write(root.path().join(format!("{i}.txt")), b"x")?;
    }
    let grant = || Grant::local(root.path(), &[], false);
    let first = scan(dir, &image(), &grant()?, |_| {})?;
    assert!(!history(dir)?[0].content_check);
    let query = |prefix: &str, filter: &str, models: bool, offset| {
        witchup_core::space_page(dir, first.id, prefix, filter, models, offset)
    };
    let top = query("", "", false, 0)?;
    assert_eq!(top.len(), 51);
    assert_eq!(top[0].name, "数据%_");
    assert!(top[0].folder);
    assert_eq!((top[0].bytes, top[0].files, top[0].total), (8, 2, 62));
    let tail = query("", "", false, 50)?;
    assert_eq!((tail.len(), tail[0].total), (5, 62));
    let sub = query("数据%_", "", true, 0)?;
    assert_eq!((sub.len(), sub[0].total), (1, 5));
    let leaf = query(r"数据%_\模型", ".txt", false, 0)?;
    assert!(!leaf[0].folder);
    assert_eq!(leaf[0].name, "b.txt");
    assert_eq!(leaf[0].total, 3);
    for p in ["..", r"C:\Windows", r"数据%_\..", r"\root", "a\0b"] {
        assert!(query(p, "", false, 0).is_err());
    }
    scan(dir, &image(), &grant()?, |_| {})?;
    assert!(query("", "", false, 0).is_err());
    Ok(())
}
#[test]
fn model_list_and_space_map_count_identical_candidates() -> Result<()> {
    let state = tempfile::tempdir()?;
    let root = tempfile::tempdir()?;
    let dir = state.path();
    recover(dir)?;
    let blobs = root.path().join("blobs");
    fs::create_dir(&blobs)?;
    fs::File::create(blobs.join("payload"))?.set_len(1024 * 1024 + 1)?;
    for name in [
        "file.part",
        "demo.gguf.witchup-vault-disabled",
        "name-q4_k_m.gguf",
        "skip.txt",
    ] {
        fs::write(root.path().join(name), b"1")?;
    }
    let id = scan(
        dir,
        &image(),
        &Grant::local(root.path(), &[], false)?,
        |_| {},
    )?
    .id;
    let items = witchup_core::model_page(dir, id, "", 0)?;
    let groups = witchup_core::space_page(dir, id, "", "", true, 0)?;
    assert_eq!((items.len(), groups.len()), (4, 4));
    for kind in ["model", "model_blob", "model_disabled", "model_partial"] {
        assert!(items.iter().any(|i| i.category == kind));
    }
    assert!(
        items
            .iter()
            .any(|i| i.precision.as_deref() == Some("q4_k_m"))
    );
    assert_eq!(groups[0].total, items.iter().map(|i| i.bytes).sum::<u64>());
    assert_eq!(
        witchup_core::space_page(dir, id, "blobs", "", true, 0)?[0].name,
        "payload"
    );
    Ok(())
}
#[test]
fn models_are_scoped_and_filtered_before_paging() -> Result<()> {
    let state = tempfile::tempdir()?;
    let root = tempfile::tempdir()?;
    let dir = state.path();
    recover(dir)?;
    for i in 0..55 {
        fs::write(root.path().join(format!("larger-{i}.txt")), b"ordinary")?;
    }
    for i in 0..52 {
        fs::write(root.path().join(format!("fixture-{i}.gguf")), b"m")?;
    }
    fs::write(root.path().join("not.gguf.txt"), b"ordinary")?;
    let grant = || Grant::local(root.path(), &[], false);
    let first = scan(dir, &image(), &grant()?, |_| {})?;
    assert!(
        page(dir, first.id, "", 0)?
            .iter()
            .all(|i| i.category != "model")
    );
    let models = witchup_core::model_page(dir, first.id, "", 0)?;
    assert_eq!(models.len(), 51);
    assert!(models.iter().all(|i| i.category == "model"));
    assert_eq!(witchup_core::model_page(dir, first.id, "", 50)?.len(), 2);
    assert_eq!(
        witchup_core::model_page(dir, first.id, "fixture-21", 0)?.len(),
        1
    );
    scan(dir, &image(), &grant()?, |_| {})?;
    assert!(witchup_core::model_page(dir, first.id, "", 0).is_err());
    Ok(())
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
    assert!(history(state)?[0].content_check);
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
    let rows = witchup_core::space_page(state.path(), partial.id, "", "", false, 0)?;
    assert_eq!(
        (rows.len(), rows[0].name.as_str(), rows[0].total),
        (1, "online", partial.bytes)
    );
    assert!(witchup_core::space_page(state.path(), baseline.id, "", "", false, 0).is_err());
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

fn duplicate_check(
    dir: &std::path::Path,
    q: &witchup_core::duplicates::Filter,
) -> Result<witchup_core::duplicates::Report> {
    witchup_core::duplicates::check(dir, &image(), q, Default::default(), |_| true, |_| {})?
        .ok_or("cancelled".into())
}
#[test]
fn quick_duplicate_check_reads_only_scoped_equal_sizes_and_revalidates() -> Result<()> {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };
    use witchup_core::duplicates::{Filter, check};
    let db = tempfile::tempdir()?;
    let dir = db.path();
    recover(dir)?;
    let root = tempfile::tempdir()?;
    let base = root.path();
    for folder in ["A", "B", "AB", "excluded"] {
        fs::create_dir(base.join(folder))?;
    }
    for (name, byte) in [
        ("A/one.gguf", 1),
        ("A/two.gguf", 1),
        ("B/one.gguf", 2),
        ("AB/copy.bin", 1),
        ("excluded/private.gguf", 1),
    ] {
        fs::write(base.join(name), vec![byte; 1 << 20])?;
    }
    fs::write(base.join("A/unique.gguf"), vec![1; 8 << 20])?;
    fs::write(base.join("B/big.dat"), vec![2; 16 << 20])?;
    fs::write(base.join("A/empty"), b"")?;
    for name in ["A/x.txt", "A/y.txt"] {
        fs::write(base.join(name), b"same")?;
    }
    fs::write(base.join("A/linked"), b"keep")?;
    fs::hard_link(base.join("A/linked"), base.join("B/link"))?;
    let grant = || Grant::inventory(base, dir, &[base.join("excluded")], false)?.quick();
    let first = scan(dir, &image(), &grant()?, |_| {})?;
    let mut q = Filter {
        id: first.id,
        models: true,
        minimum: 1,
        folder: String::new(),
    };
    let worker = image();
    assert!(
        check(
            dir,
            &worker,
            &q,
            Default::default(),
            |text| {
                assert!(text.contains("模型候选"));
                false
            },
            |_| panic!()
        )?
        .is_none()
    );
    let stop = Arc::new(AtomicBool::new(false));
    let cancelled = check(
        dir,
        &worker,
        &q,
        stop.clone(),
        |_| true,
        |_| stop.store(true, Ordering::Release),
    );
    assert!(!matches!(cancelled, Ok(Some(_))));
    assert_eq!(history(dir)?.len(), 1);
    let report = duplicate_check(dir, &q)?;
    let page = report.page(dir, 0)?;
    println!(
        "quick={} bytes, model candidates={:?}",
        first.bytes, page.stats
    );
    assert_eq!(
        (
            page.stats.eligible,
            page.stats.checked,
            page.stats.read_bytes
        ),
        (4, 3, 3 << 20)
    );
    assert_eq!((page.stats.groups, page.stats.matched), (1, 2));
    assert!(page.rows.iter().all(|m| m.path.starts_with("A\\")));
    let file = &page.rows[0];
    report.locate(dir, file.entry, |p| {
        assert_eq!(p, base.join(&file.path).canonicalize()?);
        Ok(())
    })?;
    q.folder = "A".into();
    q.models = false;
    q.minimum = 0;
    let folder = duplicate_check(dir, &q)?.page(dir, 0)?;
    assert_eq!((folder.stats.matched, folder.stats.skipped), (4, 1));
    q.folder.clear();
    let all = duplicate_check(dir, &q)?.page(dir, 0)?;
    assert_eq!((all.stats.matched, all.stats.skipped), (5, 2));
    assert_eq!(all.rows[0].copies, 3);
    fs::remove_file(base.join(&file.path))?;
    fs::write(base.join(&file.path), vec![0; 1 << 20])?;
    assert!(report.locate(dir, file.entry, |_| panic!()).is_err());
    fs::remove_file(base.join("B/one.gguf"))?;
    let next = duplicate_check(dir, &q)?.page(dir, 0)?;
    assert_eq!(next.stats.skipped, 3);
    scan(dir, &worker, &grant()?, |_| {})?;
    assert!(report.page(dir, 0).is_err());
    assert!(duplicate_check(dir, &q).is_err());
    Ok(())
}
#[test]
fn duplicate_check_paginates_across_roots_without_mutating_the_scan() -> Result<()> {
    let db = tempfile::tempdir()?;
    let dir = db.path();
    recover(dir)?;
    let a = tempfile::tempdir()?;
    duplicate_pages(db.path(), a.path(), tempfile::tempdir()?.path())
}

#[test]
#[ignore = "requires TEMP and the build tree on different volumes"]
fn duplicate_check_cross_drive() -> Result<()> {
    let db = tempfile::tempdir()?;
    recover(db.path())?;
    let a = tempfile::tempdir()?;
    let b = tempfile::tempdir_in(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target")
            .canonicalize()?,
    )?;
    assert_ne!(
        a.path().canonicalize()?.components().next(),
        b.path().canonicalize()?.components().next()
    );
    duplicate_pages(db.path(), a.path(), b.path())
}

fn duplicate_pages(dir: &std::path::Path, a: &std::path::Path, b: &std::path::Path) -> Result<()> {
    use witchup_core::duplicates::Filter;
    for i in 0..53 {
        fs::write(
            if i % 2 == 0 { a } else { b }.join(format!("{i}.txt")),
            b"group",
        )?;
    }
    let grant = Grant::combine(
        vec![
            Grant::local(a, &[dir.into()], false)?,
            Grant::local(b, &[dir.into()], false)?,
        ],
        0,
    )?
    .quick()?;
    let s = scan(dir, &image(), &grant, |_| {})?;
    let report = duplicate_check(
        dir,
        &Filter {
            id: s.id,
            models: false,
            folder: String::new(),
            minimum: 0,
        },
    )?;
    let first = report.page(dir, 0)?;
    let second = report.page(dir, 50)?;
    assert_eq!((first.rows.len(), second.rows.len()), (50, 3));
    assert_eq!(first.rows[0].group, second.rows[2].group);
    assert_eq!(second.rows[2].copies, 53);
    assert!(!history(dir)?[0].content_check);
    Ok(())
}

#[test]
fn registered_project_scans_queries_reopens_and_rejects_replaced_root() -> Result<()> {
    use witchup_core::{duplicates::Filter, projects::*, saved, tools::environment};
    let db = tempfile::tempdir()?;
    let dir = db.path();
    recover(dir)?;
    let parent = tempfile::tempdir()?;
    let root = parent.path().join("sample");
    fs::create_dir_all(root.join("child"))?;
    fs::write(root.join("SKILL.md"), b"root")?;
    fs::write(root.join("child/SKILL.md"), b"root")?;
    let id = saved::remember(dir, &root)?;
    let p = update(dir, None, Some(("sample".into(), id)), |_, _| true)?;
    let rev = Revision {
        id: p.id,
        version: p.version,
    };
    let quick = Grant::combine(saved::batch(dir, &[id], false, |_| true)?, 0)?.quick()?;
    let first = scan(dir, &image(), &quick, |_| {})?;
    drop(quick);
    let request = |scan, rev, folders| Query {
        rev,
        scan,
        folders,
        filter: String::new(),
        offset: 0,
        duplicates: false,
    };
    assert_eq!(
        query(dir, request(first.id, rev, false), |_, _| true)?
            .files
            .len(),
        2
    );
    assert!(
        !query(dir, request(first.id, rev, true), |_, _| true)?
            .folders
            .is_empty()
    );
    let report = duplicate_check(
        dir,
        &Filter {
            id: first.id,
            models: false,
            minimum: 0,
            folder: String::new(),
        },
    )?;
    assert_eq!(report.page(dir, 0)?.stats.matched, 2);
    drop(report);
    assert!(environment::save(dir, first.id, |n| n == 2)?);
    let p = update(dir, Some(rev), Some(("renamed".into(), id)), |_, _| true)?;
    let current = Revision {
        id: p.id,
        version: p.version,
    };
    recover(dir)?;
    assert_eq!(list(dir)?[0].name, "renamed");
    assert!(query(dir, request(first.id, rev, false), |_, _| true).is_err());
    let regular = Grant::inventory(&root, dir, &[], false)?;
    let second = scan(dir, &image(), &regular, |_| {})?;
    drop(regular);
    assert_eq!(
        query(dir, request(second.id, current, false), |_, _| true)?
            .files
            .len(),
        2
    );
    assert!(environment::save(dir, second.id, |n| n == 2)?);
    fs::rename(&root, parent.path().join("original"))?;
    fs::create_dir(&root)?;
    assert!(query(dir, request(second.id, current, false), |_, _| true).is_err());
    assert!(update(dir, Some(current), None, |_, _| true)?.archived);
    Ok(())
}
