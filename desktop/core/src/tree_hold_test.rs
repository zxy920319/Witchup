use super::*;
use crate::{
    coordinator::{Baseline, Event},
    delegation::{Capability, Grant, Offer, Request as Job, Target},
    review::github_delivery::HubBinding,
};
use std::process::Command;
fn git(root: &Path, args: &[&str]) -> String {
    let mut cmd = Command::new("git");
    for (k, _) in std::env::vars_os() {
        if k.to_string_lossy().starts_with("GIT_") {
            cmd.env_remove(k);
        }
    }
    let out = cmd
        .current_dir(root)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "NUL")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .args([
            "-c",
            "core.hooksPath=NUL",
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{args:?} {}",
        String::from_utf8_lossy(&out.stderr)
    );
    if args.contains(&"--dry-run") {
        assert!(out.stderr.is_empty(), "unexpected Git prune diagnostic");
    }
    String::from_utf8(out.stdout).unwrap().trim_end().to_owned()
}

#[test]
fn reversible_checkout() -> Result<()> {
    exercise(0, false)
}
#[test]
fn removal_interrupted_before_unlink() -> Result<()> {
    exercise(7, false)
}
#[test]
fn removal_interrupted_after_unlink() -> Result<()> {
    exercise(8, false)
}
#[test]
fn manual_removal_without_automation() -> Result<()> {
    exercise(1, false)
}
#[test]
fn nested_owned_checkout() -> Result<()> {
    exercise(0, true)
}
#[test]
fn nested_manual_removal() -> Result<()> {
    exercise(1, true)
}
fn exercise(interruption: u8, nested: bool) -> Result<()> {
    run_checkout(interruption, nested, None)
}
#[test]
fn joint_manual_finish_manual_remove() -> Result<()> {
    run_checkout(1, true, Some(false))
}
#[test]
fn joint_manual_finish_auto_remove() -> Result<()> {
    run_checkout(0, true, Some(false))
}
#[test]
fn joint_auto_finish_manual_remove() -> Result<()> {
    run_checkout(1, true, Some(true))
}
#[test]
fn joint_auto_finish_auto_remove() -> Result<()> {
    run_checkout(0, true, Some(true))
}
fn run_checkout(interruption: u8, nested: bool, automatic: Option<bool>) -> Result<()> {
    let path = std::env::current_exe()?
        .ancestors()
        .find(|p| p.ends_with("debug") || p.ends_with("release"))
        .unwrap()
        .join("WuMode-File-Worker.exe");
    use sha2::{Digest, Sha256};
    let image = Image {
        digest: Sha256::digest(fs::read(&path)?).into(),
        path,
    };

    let temp = tempfile::tempdir()?;
    let state = tempfile::tempdir()?;
    let dir = state.path();
    let repo = temp.path().join("repo");
    let mut tree = temp.path().join("task");
    let held = temp.path().join("task.witchup-parked");
    git(temp.path(), &["init", "-b", "main", "repo"]);
    fs::create_dir(repo.join("src"))?;
    fs::write(repo.join("src/test.txt"), b"data")?;
    fs::write(repo.join("src.md"), b"docs")?;
    if nested {
        fs::create_dir_all(repo.join(".witchup/worktrees"))?;
        fs::write(repo.join(".witchup/project.yaml"), "project_slug: demo")?;
        fs::create_dir(repo.join("desktop"))?;
        fs::write(repo.join("desktop/example.txt"), "tracked")?;
    }
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-m", "fixture"]);
    if nested {
        tree = crate::edits::task::TaskTree::prepare_delegated(dir, &repo, |_| true, || true)?;
        assert!(Selection::finished(&tree, true).is_err());
    } else {
        git(
            &repo,
            &["worktree", "add", "-b", "task", tree.to_str().unwrap()],
        );
    }
    let source = git(&tree, &["branch", "--show-current"]);
    let head = git(&tree, &["rev-parse", "HEAD"]);
    let status = |root: &Path| {
        Selection::finished(root, true)?.checkout_status(
            &Selection::finished(&repo, true)?,
            dir,
            &image,
            || true,
        )
    };
    assert_eq!(status(&repo)?, "main");
    if !nested {
        assert_eq!(status(&tree)?, "clean");
    }
    let target = Target {
        workspace: [1; 16],
        project: [2; 16],
        device: [3; 16],
        operator: [4; 16],
        ticket: [5; 16],
        execution: [6; 16],
        snapshot: [7; 16],
        revision: 1,
    };
    let mut remote = RemoteEvidence {
        ticket: None,
        hub_ticket: Some("TEST-1".into()),
        binding: Some(HubBinding {
            project: uuid(target.project),
            ticket: uuid(target.ticket),
            snapshot: uuid(target.snapshot),
            execution: uuid(target.execution),
            digest: "f".repeat(64),
        }),
        repo_id: 1,
        source_id: 1,
        source: source.clone(),
        target: "main".into(),
        state: "merged",
        head: head.clone(),
        merge: Some(head.clone()),
        included: Some(true),
        checks: Some(0),
    };
    let live = || true;
    let prepare = |p: &Path, e: Option<&RemoteEvidence>| {
        TreeHold::prepare(
            Selection::finished(p, true)?,
            Selection::finished(&repo, true)?,
            dir,
            &image,
            e,
            &live,
        )
    };
    assert!(prepare(&tree, Some(&remote)).is_err());
    let mut ledger = Ledger::open(dir)?;
    let counts = || -> Result<(i64, i64)> {
        Ok(control(dir)?.query_row(
            "SELECT (SELECT count(*) FROM checkout_assignments), (SELECT count(*) FROM tree_holds)",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?)
    };
    for days in [29, 30, 31] {
        let age = std::time::Duration::from_secs(days * 86400);
        for name in [".git", "src.md", "src/test.txt"] {
            fs::File::options()
                .write(true)
                .open(tree.join(name))?
                .set_modified(std::time::SystemTime::now() - age)?;
        }
        assert!(prepare(&tree, Some(&remote)).is_err());
        assert_eq!(counts()?, (0, 0));
        assert_eq!(git(&tree, &["rev-parse", "HEAD"]), head);
        assert!(tree.is_dir() && !held.exists());
    }
    let base = Baseline {
        workspace: checkout_identity(&open(&tree, true)?)?,
        branch: [1; 32],
        remote: [2; 32],
        head: [3; 32],
        file: [4; 32],
        contents: [5; 32],
    };
    let req = Job {
        grant: Grant {
            offer: Offer {
                version: 1,
                target,
                challenge: [8; 16],
                capability: Capability::CodexFilterChange,
            },
            lease: [9; 16],
            epoch: 1,
            issued: 1,
            expires: i64::MAX,
        },
        request: [10; 16],
        approval: [11; 16],
        worktree: [12; 32],
        baseline: base.fingerprint(),
        input: [13; 32],
    };
    let k = req.intent()?;
    ledger.admit_bound(&k, true, live, Some(&serde_json::to_vec(&req)?))?;
    let bound = Baseline {
        workspace: req.worktree,
        ..base
    };
    ledger.record(&k, Event::Approved, bound.fingerprint(), live)?;
    let db = control(dir)?;
    ledger.receipt(
        &k,
        witchup_file_worker::Launch {
            pid: 42,
            created: 123,
        },
        [42; 32],
        live,
    )?;
    let after = [14; 32];
    ledger.record(&k, Event::Result, after, live)?;
    ledger.record(&k, Event::Exited, [1; 32], live)?;
    ledger.prepare_change(&k, bound, bound, after, live)?;
    for (seq, _) in ledger.pending(&k)? {
        ledger.acknowledge(&k, seq)?
    }
    ledger.register_checkout(&req, base, after, live)?;
    if nested {
        // A matching active assignment and Git path alone cannot establish creation.
        let saved: Vec<u8> = db.query_row(
            "SELECT locator FROM created_checkout WHERE root=?",
            [base.workspace],
            |r| r.get(0),
        )?;
        db.execute(
            "DELETE FROM created_checkout WHERE root=?",
            [base.workspace],
        )?;
        assert!(CheckoutRemoval::register(dir, target.execution, &tree, &repo, "TEST-1").is_err());
        db.execute(
            "INSERT INTO created_checkout(root,locator) VALUES(?,?)",
            params![base.workspace, saved],
        )?;
    }
    CheckoutRemoval::register(dir, target.execution, &tree, &repo, "TEST-1")?;
    assert!(prepare(&tree, Some(&remote)).is_err());
    ledger.record(&k, Event::Applied, after, live)?;
    let seq = ledger.pending(&k)?[0].0;
    ledger.acknowledge(&k, seq)?;
    ledger.release_checkout(&req, seq)?;
    if !nested {
        remote.binding.as_mut().unwrap().snapshot = uuid([15; 16]);
        assert!(prepare(&tree, Some(&remote)).is_err());
        remote.binding.as_mut().unwrap().snapshot = uuid(target.snapshot);

        assert_eq!(counts()?, (1, 0));
        remote.checks = None;
        assert!(prepare(&tree, Some(&remote)).is_err());
        remote.checks = Some(0);
        remote.included = None;
        assert!(prepare(&tree, Some(&remote)).is_err());
        remote.included = Some(true);
        git(&repo, &["worktree", "lock", tree.to_str().unwrap()]);
        assert!(prepare(&tree, Some(&remote)).is_err());
        assert_eq!(status(&tree)?, "locked");
        git(&repo, &["worktree", "unlock", tree.to_str().unwrap()]);
        git(&tree, &["switch", "--detach"]);
        assert!(prepare(&tree, Some(&remote)).is_err());
        assert_eq!(git(&tree, &["rev-parse", "HEAD"]), head);
        assert_eq!(status(&tree)?, "detached");
        git(&tree, &["switch", "task"]);
        {
            use std::os::windows::fs::OpenOptionsExt;
            let _busy = fs::File::options()
                .read(true)
                .share_mode(0)
                .open(tree.join("src.md"))?;
            assert_eq!(status(&tree)?, "open");
            assert!(prepare(&tree, Some(&remote)).is_err());
        }
        assert_eq!(counts()?, (1, 0));
        assert!(tree.is_dir() && !held.exists());
        let stale = prepare(&tree, Some(&remote))?;
        git(&tree, &["switch", "-c", "different"]);
        git(&tree, &["commit", "--allow-empty", "-m", "after review"]);
        assert_ne!(git(&tree, &["rev-parse", "HEAD"]), head);
        assert!(stale.apply(&live).is_err());
        assert_eq!(counts()?, (1, 0));
        assert!(!held.exists());
        git(&tree, &["switch", "task"]);
        let busy_plan = prepare(&tree, Some(&remote))?;
        {
            use std::os::windows::fs::OpenOptionsExt;
            let _busy = fs::File::options()
                .read(true)
                .share_mode(0)
                .open(tree.join("src.md"))?;
            assert!(busy_plan.apply(&live).is_err());
        }
        assert_eq!(counts()?, (1, 0));
        assert!(tree.is_dir() && !held.exists());
        let plan = prepare(&tree, Some(&remote))?;
        assert_eq!(counts()?, (1, 0));
        assert_eq!(plan.totals(), (2, 8));
        fs::write(repo.join(".git/info/exclude"), ".env\n")?;
        fs::write(tree.join(".env"), "secret fixture")?;
        assert_eq!(git(&tree, &["status", "--porcelain"]), "");
        assert!(plan.apply(&live).is_err());
        assert!(prepare(&tree, Some(&remote)).is_err());
        assert_eq!(status(&tree)?, "extra");
        assert_eq!(fs::read(tree.join(".env"))?, b"secret fixture");
        fs::remove_file(tree.join(".env"))?;
        fs::write(tree.join("src/test.txt"), b"changed")?;
        assert_eq!(status(&tree)?, "dirty");
        assert!(prepare(&tree, Some(&remote)).is_err());
        git(&tree, &["add", "."]);
        assert!(prepare(&tree, Some(&remote)).is_err());
        git(
            &tree,
            &["restore", "--staged", "--worktree", "src/test.txt"],
        );
        git(&repo, &["repack", "-ad"]);

        let plan = prepare(&tree, Some(&remote))?;
        assert!(plan.apply(&|| false).is_err());

        prepare(&tree, Some(&remote))?.apply(&live)?;
        assert!(held.is_dir() && !tree.exists());
        // A parked checkout must survive even the most aggressive Git dry run.
        assert_eq!(
            git(
                &repo,
                &[
                    "worktree",
                    "prune",
                    "--dry-run",
                    "--verbose",
                    "--expire=now"
                ]
            ),
            ""
        );
        assert!(Ledger::require_idle(dir, &local_directory(&held.join("src"))?).is_err());
        let marker = repo.join(".git/worktrees/task/locked");
        let swapped = marker.with_file_name("original-lock");
        fs::rename(&marker, &swapped)?;
        fs::copy(&swapped, &marker)?;
        assert!(prepare(&held, None).is_err());
        fs::remove_file(&marker)?;
        fs::rename(&swapped, &marker)?;
        assert!(git(&repo, &["worktree", "list", "--porcelain"]).contains("locked Witchup"));
        fs::create_dir(&tree)?;
        assert!(prepare(&held, None).is_err());
        fs::remove_dir(&tree)?;
        git(&repo, &["commit", "--allow-empty", "-m", "next"]);

        prepare(&held, None)?.apply(&live)?;
        assert!(!held.exists());
        assert_eq!(git(&tree, &["rev-parse", "HEAD"]), head);
        assert_eq!(git(&tree, &["status", "--porcelain"]), "");
        assert!(!git(&repo, &["worktree", "list", "--porcelain"]).contains("locked"));
        assert_eq!(fs::read(tree.join("src/test.txt"))?, b"data");
        for point in 1..=4 {
            let start = prepare(&tree, Some(&remote))?;
            STOP.set(point);
            if point <= 2 {
                assert!(start.apply(&live).is_err());
            } else {
                start.apply(&live)?;
                assert!(prepare(&held, None)?.apply(&live).is_err());
            }
            assert_eq!(STOP.get(), 0);
            let source = if held.is_dir() { &held } else { &tree };
            prepare(source, None)?.apply(&live)?;
            assert_eq!(git(&tree, &["status", "--porcelain"]), "");
            assert!(!held.exists());
            assert!(!git(&repo, &["worktree", "list", "--porcelain"]).contains("locked"));
        }
    }
    let load = || CheckoutRemoval::load(dir, target.execution);
    let query = || {
        Ok(RemoteEvidence {
            ticket: None,
            hub_ticket: remote.hub_ticket.clone(),
            binding: remote.binding.clone(),
            repo_id: 1,
            source_id: 1,
            source: remote.source.clone(),
            target: remote.target.clone(),
            state: "merged",
            head: head.clone(),
            merge: Some(head.clone()),
            included: Some(true),
            checks: Some(0),
        })
    };
    if let Some(finish) = automatic {
        use crate::tools::proposal::completion;
        let remove = interruption == 0;
        if remove {
            load()?.choose(dir, true, |_| true)?;
        }
        assert_eq!(load()?.automatic(), remove);
        assert!(!completion::read(dir, k.execution)?.enabled);
        let done = std::cell::Cell::new(false);
        let evidence = || {
            if done.get() {
                query()
            } else {
                Err("not done".into())
            }
        };
        let before = load()?.verify_and_remove(dir, &image, false, &live, evidence, |_| panic!());
        assert!(!before.unwrap_or(false) && tree.exists());
        done.set(completion::simulated_completion(
            dir,
            k.execution,
            finish,
            || {
                assert!(!finish);
                true
            },
        )?);
        assert!(done.get());
        assert_eq!(
            completion::read(dir, k.execution)?.state,
            if finish { "done" } else { "off" }
        );
        assert_eq!(load()?.automatic(), remove);
        fs::write(tree.join("unexpected"), "keep")?;
        assert!(
            load()?
                .verify_and_remove(dir, &image, !remove, &live, evidence, |_| panic!())
                .is_err()
        );
        assert!(done.get() && tree.exists());
        fs::remove_file(tree.join("unexpected"))?;
        let removed =
            load()?.verify_and_remove(dir, &image, false, &live, evidence, |_| panic!())?;
        assert_eq!(removed, remove);
        if !remove {
            assert!(tree.exists());
            assert!(load()?.verify_and_remove(dir, &image, true, &live, evidence, |_| true)?);
        }
        assert!(!tree.exists());
        assert_eq!(load()?.status(), "removed");
        assert_eq!(git(&repo, &["rev-parse", &source]), head);
        assert!(!git(&repo, &["worktree", "list", "--porcelain"]).contains(&source));
        fs::create_dir(&tree)?;
        fs::write(tree.join("keep"), "keep")?;
        assert!(!load()?.verify_and_remove(dir, &image, false, &live, evidence, |_| panic!())?);
        assert!(tree.join("keep").exists());
        return Ok(());
    }
    if nested {
        let c = control(dir)?;
        let saved: Vec<u8> =
            c.query_row("SELECT locator FROM created_checkout", [], |r| r.get(0))?;
        c.execute("UPDATE created_checkout SET locator=randomblob(32)", [])?;
        assert_eq!(load()?.status(), "protected");
        assert!(!load()?.verify_and_remove(dir, &image, true, &live, query, |_| panic!())?);
        c.execute("UPDATE created_checkout SET locator=?", [saved])?;
        let before = tree.with_file_name("original");
        fs::rename(&tree, &before)?;
        fs::create_dir(&tree)?;
        fs::write(tree.join("replacement"), "unrelated")?;
        assert!(
            load()?
                .verify_and_remove(dir, &image, true, &live, query, |_| panic!())
                .is_err()
        );
        assert_eq!(fs::read(tree.join("replacement"))?, b"unrelated");
        fs::rename(&tree, tree.with_file_name("replacement"))?;
        fs::rename(&before, &tree)?;
        let sibling = repo.join(".witchup/worktrees/sibling");
        fs::create_dir(&sibling)?;
        fs::write(sibling.join("keep"), "keep")?;
        let relative = tree.strip_prefix(&repo)?.to_str().unwrap();
        git(&repo, &["add", "-f", "--", relative]);
        assert!(
            load()?
                .verify_and_remove(dir, &image, true, &live, query, |_| panic!())
                .is_err()
        );
        git(&repo, &["restore", "--staged", "--", relative]);
        let extra = tree.join(".witchup/private");
        fs::write(&extra, "keep")?;
        assert!(
            load()?
                .verify_and_remove(dir, &image, true, &live, query, |_| true)
                .is_err()
        );
        fs::remove_file(extra)?;
        if interruption == 1 {
            assert!(load()?.verify_and_remove(dir, &image, true, &live, query, |_| true)?);
        } else {
            assert!(load()?.choose(dir, true, |_| true)?);
            assert!(load()?.verify_and_remove(dir, &image, false, &live, query, |_| panic!())?);
        }
        assert_eq!(load()?.status(), "removed");
        assert_eq!(git(&repo, &["rev-parse", &source]), head);
        assert!(!git(&repo, &["worktree", "list", "--porcelain"]).contains(&source));
        assert!(sibling.join("keep").exists() && repo.join(".witchup/project.yaml").exists());
        return Ok(());
    }
    assert!(!load()?.automatic());
    assert!(!load()?.verify_and_remove(dir, &image, false, &live, query, |_| panic!())?);
    assert!(!load()?.verify_and_remove(dir, &image, true, &live, query, |_| false)?);
    assert!(load()?.choose(dir, true, |_| true)?);
    let old = load()?;
    assert!(old.automatic());
    assert_eq!(CheckoutRemoval::pending(dir)?, vec![target.execution]);
    load()?.choose(dir, false, |_| panic!())?;
    assert!(
        old.verify_and_remove(dir, &image, false, &live, query, |_| panic!())
            .is_err()
    );
    assert!(tree.exists());
    load()?.choose(dir, true, |_| true)?;
    // Reopen between the two authenticated reads. Neither a saved completion
    // nor a successful manual confirmation should survive the second read.
    let reads = std::cell::Cell::new(0);
    assert!(
        load()?
            .verify_and_remove(
                dir,
                &image,
                true,
                &live,
                || {
                    reads.set(reads.get() + 1);
                    if reads.get() == 1 {
                        query()
                    } else {
                        Err("completion changed".into())
                    }
                },
                |_| true
            )
            .is_err()
    );
    assert_eq!(reads.get(), 2);
    let cancel = load()?;
    reads.set(0);
    assert!(
        cancel
            .verify_and_remove(
                dir,
                &image,
                false,
                &live,
                || {
                    reads.set(reads.get() + 1);
                    if reads.get() == 2 {
                        load()?.choose(dir, false, |_| panic!())?;
                    }
                    query()
                },
                |_| panic!()
            )
            .is_err()
    );
    assert!(!load()?.automatic());
    assert!(tree.join("src/test.txt").exists());
    assert!(!load()?.choose(dir, true, |_| false)?);
    assert!(!load()?.automatic());
    load()?.choose(dir, true, |_| true)?;
    let job = load()?;
    assert!(
        job.verify_and_remove(
            dir,
            &image,
            false,
            &live,
            || Err("offline".into()),
            |_| panic!()
        )
        .is_err()
    );
    assert!(
        job.verify_and_remove(dir, &image, true, &live, query, |_| {
            fs::write(tree.join("late"), b"keep").unwrap();
            true
        })
        .is_err()
    );
    assert_eq!(fs::read(tree.join("late"))?, b"keep");
    fs::remove_file(tree.join("late"))?;
    if interruption == 1 {
        job.choose(dir, false, |_| panic!())?;
        assert!(
            load()?.verify_and_remove(dir, &image, true, &live, query, |description| {
                description.contains("task") && description.contains("main")
            })?
        );
    } else if interruption == 0 {
        assert!(job.verify_and_remove(dir, &image, false, &live, query, |_| panic!())?);
    } else {
        STOP.set(interruption);
        assert!(
            job.verify_and_remove(dir, &image, true, &live, query, |_| true)
                .is_err()
        );
        assert_eq!(STOP.get(), 0);
        if interruption == 7 {
            assert_eq!(load()?.status(), "deleting");
            assert!(!load()?.verify_and_remove(dir, &image, true, &live, query, |_| true)?);
            assert!(tree.join("src/test.txt").exists());
            return Ok(());
        }
    }
    assert_eq!(load()?.status(), "removed");
    assert!(CheckoutRemoval::pending(dir)?.is_empty());
    assert!(!tree.exists());
    assert!(!git(&repo, &["worktree", "list", "--porcelain"]).contains("refs/heads/task"));
    assert_eq!(git(&repo, &["rev-parse", "task"]), head);
    fs::create_dir(&tree)?;
    fs::write(tree.join("new"), b"keep")?;
    assert!(
        !old.verify_and_remove(dir, &image, true, &live, query, |_| true)
            .unwrap_or(false)
    );
    assert!(tree.join("new").exists());
    Ok(())
}

#[test]
fn local_merged_roundtrip() -> Result<()> {
    let path = std::env::current_exe()?
        .ancestors()
        .find(|p| p.ends_with("debug") || p.ends_with("release"))
        .unwrap()
        .join("WuMode-File-Worker.exe");
    use sha2::{Digest, Sha256};
    let image = Image {
        digest: Sha256::digest(fs::read(&path)?).into(),
        path,
    };
    let temp = tempfile::tempdir()?;
    let state = tempfile::tempdir()?;
    let dir = state.path();
    let repo = temp.path().join("repo");
    let tree = temp.path().join("task");
    let held = temp.path().join("task.witchup-parked");
    git(temp.path(), &["init", "-b", "main", "repo"]);
    fs::write(repo.join("hello.txt"), b"fixture")?;
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-m", "fixture"]);
    git(
        &repo,
        &["worktree", "add", "-b", "task", tree.to_str().unwrap()],
    );
    assert!(crate::review::tree_usage(&tree, &repo, dir, &|| true)?.0 >= 7);
    let plan = || {
        TreeHold::prepare_local(
            Selection::finished(&tree, true)?,
            Selection::finished(&repo, true)?,
            dir,
            &image,
            &|| true,
        )
    };
    fs::write(tree.join("hello.txt"), b"local changes")?;
    assert!(plan().is_err());
    fs::write(tree.join("hello.txt"), b"fixture")?;
    plan()?.apply(&|| true)?;
    assert!(held.exists() && !tree.exists());
    TreeHold::prepare(
        Selection::finished(&held, true)?,
        Selection::finished(&repo, true)?,
        dir,
        &image,
        None,
        &|| true,
    )?
    .apply(&|| true)?;
    assert_eq!(fs::read(tree.join("hello.txt"))?, b"fixture");
    fs::write(tree.join("hello.txt"), b"next")?;
    git(&tree, &["add", "."]);
    git(&tree, &["commit", "-m", "unmerged"]);
    assert!(plan().is_err());
    TreeHold::prepare_manual(
        Selection::finished(&tree, true)?,
        Selection::finished(&repo, true)?,
        dir,
        &image,
        &|| true,
        true,
    )?
    .apply(&|| true)?;
    TreeHold::prepare(
        Selection::finished(&held, true)?,
        Selection::finished(&repo, true)?,
        dir,
        &image,
        None,
        &|| true,
    )?
    .apply(&|| true)?;
    assert_eq!(fs::read(tree.join("hello.txt"))?, b"next");
    TreeHold::prepare_manual(
        Selection::finished(&tree, true)?,
        Selection::finished(&repo, true)?,
        dir,
        &image,
        &|| true,
        true,
    )?
    .delete_manual(&|| true)?;
    assert!(!tree.exists());
    assert!(repo.join(".git/refs/heads/task").exists());
    assert_eq!(crate::review::registrations(&repo)?.len(), 1);
    let nested = repo.join(".witchup/worktrees/example");
    git(
        &repo,
        &["worktree", "add", "-b", "example", nested.to_str().unwrap()],
    );
    let remove = || {
        TreeHold::remove_registered(
            &nested,
            Selection::finished(&repo, true)?,
            dir,
            &image,
            &|| true,
            false,
        )
    };
    fs::write(nested.join("hello.txt"), b"dirty")?;
    assert!(remove().is_err());
    fs::write(nested.join("hello.txt"), b"fixture")?;
    remove()?;
    assert!(!nested.exists());
    assert!(repo.join(".git/refs/heads/example").exists());
    Ok(())
}
