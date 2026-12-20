//! Compatibility probe for validation/compare.py. Accept generated fixtures only.
use sha2::{Digest, Sha256};
use std::{env, fs, time::Instant};
use witchup_core::{Grant, Image, Result, page, scan};
use witchup_core::{Summary, observer, projects, saved};
fn register(dir: &std::path::Path, root: &std::path::Path) -> Result<projects::Revision> {
    let saved = saved::remember(dir, root)?;
    let item = projects::update(dir, None, Some(("probe".into(), saved)), |_, _| true)?;
    Ok(projects::Revision {
        id: item.id,
        version: item.version,
    })
}
fn cross_check(
    dir: &std::path::Path,
    rev: projects::Revision,
    run: &Summary,
) -> Result<Vec<String>> {
    let query = || projects::Query {
        rev,
        scan: run.id,
        offset: 0,
        filter: String::new(),
        folders: false,
        duplicates: true,
    };
    assert!(projects::query(dir, query(), |_, _| false).is_err());
    let result = projects::query(dir, query(), |_, _| true)?;
    assert!(
        result
            .device
            .eq_ignore_ascii_case(&std::env::var("COMPUTERNAME")?)
    );
    assert_eq!(result.change, run.change);
    let menu = observer::Menu::open(dir)?;
    let token = menu.list()[0].token.clone();
    let mut session = menu.select(dir, &token, |_, _| true)?;
    let reading = session.poll(dir, &token, || true)?.ok_or("no summary")?;
    assert_eq!(
        (reading.scan, reading.files, reading.bytes),
        (run.id, run.files, run.bytes)
    );
    assert_eq!(reading.change, run.change.as_ref().map(|c| c.delta));
    let mut names = result.files.into_iter().map(|r| r.path).collect::<Vec<_>>();
    names.sort();
    Ok(names)
}
fn main() -> Result<()> {
    let root = env::current_dir()?;
    if !root
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .starts_with("probe057-")
    {
        return Err("fixture required".into());
    }
    let dir = tempfile::tempdir()?;
    if env::args().nth(1).as_deref() == Some("--finished") {
        let summary = witchup_core::review::Selection::finished(&root, true)?
            .estimate(dir.path(), || true)?;
        println!("{}", serde_json::to_string(&summary)?);
        return Ok(());
    }
    let path = env::current_exe()?
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("witchup-file-worker.exe");
    let digest = Sha256::digest(fs::read(&path)?).into();
    let image = Image { path, digest };
    if env::args().nth(1).as_deref() == Some("--trend") {
        let rev = register(dir.path(), &root)?;
        let grant = Grant::local(&root, &[dir.path().to_owned()], false)?;
        for _ in 0..2 {
            if std::io::stdin().read_line(&mut String::new())? == 0 {
                return Err("missing fixture".into());
            }
            let run = scan(dir.path(), &image, &grant, |_| {})?;
            assert_eq!(run.status, "complete");
            assert!(cross_check(dir.path(), rev, &run)?.is_empty());
            let recent = witchup_core::history(dir.path())?;
            assert_eq!(recent[0].change, run.change);
            let ranking = witchup_core::folders(dir.path(), run.id, "", 0)?;
            println!("{}", serde_json::to_string(&(run, ranking))?);
        }
        return Ok(());
    }
    if env::args().nth(1).as_deref() == Some("--temp-rules") {
        use witchup_core::cleanup;
        let temp = root.join("Temp");
        let state = root.join("probe-state");
        let protected = temp.join("protected");
        if env::var_os("LOCALAPPDATA").as_deref() != Some(root.as_os_str())
            || !state.is_dir()
            || state.symlink_metadata()?.file_type().is_symlink()
            || fs::canonicalize(&state)? != fs::canonicalize(&root)?.join("probe-state")
        {
            return Err("isolated fixture required".into());
        }
        let rules = cleanup::records(&state)?.rules;
        match env::args().nth(2).as_deref() {
            Some("protect") if rules.is_empty() => {
                cleanup::add(&state, &protected, "protect")?;
                cleanup::add(&state, &protected.join("child"), "allow")?;
            }
            Some("remove") if rules.len() == 2 => {
                let rule = rules
                    .iter()
                    .find(|r| r.kind == "protect")
                    .ok_or("missing")?;
                cleanup::remove(&state, rule.id)?;
            }
            Some("read") => {}
            _ => return Err("unexpected state".into()),
        }
        let grant = Grant::local(&temp, std::slice::from_ref(&state), true)?;
        let run = scan(&state, &image, &grant, |_| {})?;
        let p = cleanup::Preview::inspect(&state, &temp, run.id)?;
        assert!(p.rows.iter().all(|r| r.allocated.is_some()));
        let choices = p
            .rows
            .iter()
            .map(|r| (&r.relative, r.kind))
            .collect::<std::collections::BTreeMap<_, _>>();
        println!("{}", serde_json::to_string(&choices)?);
        return Ok(());
    }
    if env::args().nth(1).as_deref() == Some("--cleanup") {
        use witchup_core::cleanup;
        let state = dir.path();
        cleanup::add(state, &root, "allow")?;
        cleanup::add(state, &root.join("protected"), "protect")?;
        let grant = Grant::local(&root, &[state.into()], true)?;
        let run = scan(state, &image, &grant, |_| {})?;
        let p = cleanup::Preview::inspect(state, &root, run.id)?;
        let row = p
            .rows
            .iter()
            .find(|r| r.relative == "30.tmp")
            .ok_or("missing")?;
        assert_eq!(fs::read(root.join("30.tmp"))?, b"fixture");
        assert!(!cleanup::prefer(
            state,
            &root,
            run.id,
            row.entry,
            "keep",
            |_, _| false
        )?);
        for choice in ["keep", "important", "mute", "later30", "later90"] {
            assert!(cleanup::prefer(
                state,
                &root,
                run.id,
                row.entry,
                choice,
                |_, _| true
            )?);
            assert!(p.apply(state, &image, row).is_err());
            let next = cleanup::Preview::inspect(state, &root, run.id)?;
            assert!(!next.rows.iter().any(|r| r.entry == row.entry));
            let rule = cleanup::records(state)?
                .rules
                .into_iter()
                .find(|r| r.kind == choice)
                .ok_or("missing preference")?;
            cleanup::remove(state, rule.id)?;
            assert!(
                cleanup::Preview::inspect(state, &root, run.id)?
                    .rows
                    .iter()
                    .any(|r| r.entry == row.entry)
            );
        }
        let id = p.apply(state, &image, row)?;
        assert!(!root.join("30.tmp").exists());
        cleanup::restore(state, &root, id, &image)?;
        assert_eq!(fs::read(root.join("30.tmp"))?, b"fixture");
        let choices = p
            .rows
            .iter()
            .map(|r| (&r.relative, r.kind))
            .collect::<std::collections::BTreeMap<_, _>>();
        println!("{}", serde_json::to_string(&choices)?);
        return Ok(());
    }
    if env::args().nth(1).as_deref() == Some("--advice") {
        let g = Grant::local(&root, &[], false)?;
        let summary = scan(dir.path(), &image, &g, |_| {})?;
        let rows = page(dir.path(), summary.id, "", 0)?;
        let advice = rows
            .into_iter()
            .map(|r| (r.path, r.advice))
            .collect::<std::collections::BTreeMap<_, _>>();
        println!("{}", serde_json::to_string(&advice)?);
        return Ok(());
    }
    if env::args().nth(1).as_deref() == Some("--daily") {
        let rev = register(dir.path(), &root)?;
        for hash in [false, true] {
            let summary = scan(
                dir.path(),
                &image,
                &Grant::local(&root, &[dir.path().to_owned()], hash)?,
                |_| {},
            )?;
            assert_eq!(summary.status, "complete");
            let mut levels = Vec::new();
            for prefix in ["", "many\\", "many\\nested\\"] {
                let rows = witchup_core::folders(dir.path(), summary.id, prefix, 0)?;
                levels.push(
                    rows.into_iter()
                        .map(|r| (r.name, r.bytes, r.files, r.total))
                        .collect::<Vec<_>>(),
                );
            }
            let mut matches =
                witchup_core::selected_page(dir.path(), summary.id, "", 0, false, Some(0))?
                    .into_iter()
                    .map(|r| r.path)
                    .collect::<Vec<_>>();
            matches.sort();
            assert_eq!(matches, cross_check(dir.path(), rev, &summary)?);
            let mut large = witchup_core::selected_page(
                dir.path(),
                summary.id,
                "",
                0,
                false,
                Some(16 * 1024 * 1024),
            )?
            .into_iter()
            .map(|r| r.path)
            .collect::<Vec<_>>();
            large.sort();
            for (i, prefix) in ["many\\", ""].iter().enumerate() {
                let back = witchup_core::folders(dir.path(), summary.id, prefix, 0)?;
                assert_eq!(
                    levels[1 - i],
                    back.into_iter()
                        .map(|r| (r.name, r.bytes, r.files, r.total))
                        .collect::<Vec<_>>()
                );
            }
            let page2 = page(dir.path(), summary.id, "", 50)?;
            let narrowed = page(dir.path(), summary.id, "one big", 0)?;
            assert_eq!(narrowed[0].path, "many\\nested\\one big");
            assert_eq!(
                narrowed[0].entry,
                page(dir.path(), summary.id, "", 0)?[0].entry
            );
            assert!(page2.iter().all(|row| row.entry != narrowed[0].entry));
            println!(
                "{}",
                serde_json::to_string(&(levels, matches, large, page2.len(), narrowed.len()))?
            );
        }
        return Ok(());
    }
    let t = Instant::now();
    let summary = scan(dir.path(), &image, &Grant::local(&root, &[], true)?, |_| {})?;
    let scan_time = t.elapsed();
    let rows = page(dir.path(), summary.id, "", 0)?;
    if env::args().nth(1).as_deref() == Some("--acl") {
        let names = rows.iter().map(|row| row.path.as_str()).collect::<Vec<_>>();
        println!("{}", serde_json::to_string(&(summary, names))?);
        return Ok(());
    }
    let protected = rows.iter().filter(|v| v.category == "protected").count();
    let twins = rows.iter().filter(|v| v.duplicate).count();
    println!(
        "{} {} {} {} {} {} {} {}",
        summary.files,
        summary.bytes,
        summary.allocated.ok_or("unknown allocation")?,
        protected,
        twins,
        summary.errors,
        summary.excluded,
        summary.offline
    );
    eprintln!("scan+startup={scan_time:?}, first page={:?}", t.elapsed());
    Ok(())
}
