#![cfg(windows)]
use std::{
    cell::Cell,
    fs::{self, File},
    os::windows::fs::OpenOptionsExt,
    path::Path,
    process::Command,
    time::{Duration, SystemTime},
};
use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_BACKUP_SEMANTICS, FILE_WRITE_ATTRIBUTES};
use witchup_core::{
    reports::plan,
    worktrees::patrol::{self, Policy},
};

fn git(dir: &Path, args: &[&str]) -> String {
    let o = Command::new("git")
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "NUL")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "{args:?} {}",
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8(o.stdout).unwrap().trim().into()
}

// Backdate only synthetic fixtures so production's ten-minute gate runs unchanged.
fn age(p: &Path) {
    if p.is_dir() {
        for child in fs::read_dir(p).unwrap() {
            age(&child.unwrap().path());
        }
    }
    File::options()
        .access_mode(FILE_WRITE_ATTRIBUTES)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(p)
        .unwrap()
        .set_modified(SystemTime::now() - Duration::from_secs(1200))
        .unwrap();
}

#[test]
fn recycle_merged_checkouts() {
    for target in ["main", "master", "develop", "release/next"] {
        for mode in ["--ff-only", "--no-ff"] {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path();
            let repo = root.join("primary");
            let tree = root.join("work tree");
            let state = root.join("state");
            fs::create_dir(&state).unwrap();
            git(root, &["init", "-b", target, "primary"]);
            git(&repo, &["commit", "--allow-empty", "-m", "base"]);
            git(&repo, &["worktree", "add", "-b", "topic", "../work tree"]);
            git(&repo, &["config", "gitflow.branch.develop", target]);
            let path = tree.join("file");
            fs::write(&path, "content").unwrap();
            git(&tree, &["add", "."]);
            git(&tree, &["commit", "-m", "feature"]);
            let head = git(&tree, &["rev-parse", "HEAD"]);
            git(
                root,
                &["clone", "--bare", "--no-local", "primary", "remote.git"],
            );
            git(&repo, &["update-ref", "refs/remotes/fixture/topic", &head]);
            let policy = Policy::detect([1; 16], root, &repo).unwrap();
            let run = |execute| {
                patrol::run(&state, &policy, root, execute, || true)
                    .unwrap()
                    .join("\n")
            };
            assert!(run(true).contains("尚未合入"));
            git(&repo, &["merge", mode, "--no-edit", "topic"]);
            assert!(!plan::Config::default().recycle);
            assert!(run(false).contains("等待巡检复核"));
            assert!(tree.exists());
            let admin = repo.join(".git/worktrees");
            if target == "main" && mode == "--ff-only" {
                let reason = run(true);
                assert!(reason.contains("近期"), "{reason}");
                age(&tree);
                age(&admin);
                let handle = File::open(&path).unwrap();
                let reason = run(true);
                assert!(reason.contains("占用"), "{reason}");
                drop(handle);
                fs::create_dir(repo.join(".witchup")).unwrap();
                let marker = repo.join(".witchup/project.yaml");
                fs::write(&marker, "project_slug: test").unwrap();
                assert!(run(true).contains("Hub"));
                fs::remove_file(marker).unwrap();
                let count = Cell::new(0);
                let rows = patrol::run(&state, &policy, root, true, || {
                    count.set(count.get() + 1);
                    if count.get() == 2 {
                        fs::write(&path, "changed").unwrap();
                    }
                    true
                })
                .unwrap();
                assert!(rows[0].contains("复查"), "{rows:?}");
                assert_eq!(fs::read_to_string(&path).unwrap(), "changed");
                patrol::log(&state, Some(&rows)).unwrap();
                assert_eq!(patrol::log(&state, None).unwrap(), rows);
                fs::write(&path, "content").unwrap();
            }
            age(&tree);
            age(&admin);
            let result = run(true);
            assert!(result.contains("已移除"), "{target} {mode} {result}");
            assert!(!tree.exists());
            let log = patrol::history(&state).unwrap();
            assert_eq!(log.len(), 1);
            assert_eq!(log[0]["branch"], "topic");
            assert!(log[0]["path"].as_str().unwrap().ends_with("work tree"));
            assert!(repo.join("file").exists());
            assert_eq!(log[0]["branchDeleted"], true, "{result}");
            assert_eq!(log[0]["head"], head);
            assert!(git(&repo, &["branch", "--list", "topic"]).is_empty());
            assert_eq!(
                git(&repo, &["rev-parse", "refs/remotes/fixture/topic"]),
                head
            );
            assert_eq!(
                git(&root.join("remote.git"), &["rev-parse", "refs/heads/topic"]),
                head
            );
            assert_eq!(git(&repo, &["merge-base", &head, target]), head);
            assert_eq!(
                git(&repo, &["worktree", "list", "--porcelain"])
                    .matches("worktree ")
                    .count(),
                1
            );
        }
    }
}

#[test]
fn saved_consent_round_trip() -> witchup_core::Result<()> {
    let state = tempfile::tempdir()?;
    let root = tempfile::tempdir()?;
    let dir = state.path();
    git(root.path(), &["init", "-b", "develop"]);
    git(root.path(), &["commit", "--allow-empty", "-m", "base"]);
    let id = witchup_core::saved::remember(dir, root.path())?;
    let mut cfg = plan::Config {
        roots: vec![plan::Rule { id, threshold: 30 }],
        limit: 20,
        delta: 50,
        persistent: true,
        ..Default::default()
    };
    let mut old = serde_json::to_value(&cfg)?;
    old.as_object_mut().unwrap().remove("recycle_local_merged");
    old["recycle_verified"] = serde_json::json!(true);
    assert!(!serde_json::from_value::<plan::Config>(old.clone())?.recycle);
    old.as_object_mut().unwrap().remove("recycle_verified");
    old.as_object_mut().unwrap().remove("worktrees");
    assert_eq!(serde_json::from_value::<plan::Config>(old)?, cfg);
    cfg.worktrees.push(Policy::register(
        id,
        root.path(),
        root.path(),
        "develop".into(),
    )?);
    cfg.recycle = true;
    plan::persist(dir, Some(&cfg))?;
    cfg.worktrees.clear();
    cfg.recycle = false;
    assert_eq!(plan::restore(dir)?, Some(cfg.clone()));
    for enabled in [false, true, false] {
        cfg.recycle = enabled;
        plan::persist(dir, Some(&cfg))?;
        assert_eq!(plan::restore(dir)?, Some(cfg.clone()));
    }
    Ok(())
}

#[test]
fn discovery_uses_each_repositories_defaults() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    for b in ["main", "develop", "master"] {
        let dir = root.join("projects").join(b);
        fs::create_dir_all(&dir).unwrap();
        git(&dir, &["init", "-b", b]);
        git(&dir, &["commit", "--allow-empty", "-m", "base"]);
        assert_eq!(Policy::detect([2; 16], root, &dir).unwrap().target, b);
    }
    let repo = root.join("projects/main");
    git(&repo, &["worktree", "add", "-b", "topic", "../linked"]);
    let (all, n) = patrol::discover(root, || true).unwrap();
    assert_eq!((all.len(), n), (3, 0));
    git(&repo, &["branch", "develop"]);
    let detect = || Policy::detect([2; 16], root, &repo);
    assert!(detect().is_err());
    git(
        &repo,
        &["update-ref", "refs/remotes/origin/develop", "HEAD"],
    );
    git(
        &repo,
        &[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/develop",
        ],
    );
    assert_eq!(detect().unwrap().target, "develop");
    git(&repo, &["config", "gitflow.branch.develop", "main"]);
    assert_eq!(detect().unwrap().target, "main");
    git(&repo, &["config", "gitflow.branch.develop", "missing"]);
    assert!(detect().is_err());
    assert!(patrol::discover(root, || false).is_err());
}

#[test]
fn remove_verified_rewrites_and_redundant_dependencies() {
    for mode in ["squash", "rebase"] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let repo = root.join("primary");
        let work = root.join("work");
        let state = root.join("state");
        fs::create_dir(&state).unwrap();
        git(root, &["init", "-b", "main", "primary"]);
        for name in ["package.json", "package-lock.json"] {
            fs::write(repo.join(name), "{}").unwrap();
        }
        fs::write(repo.join(".gitignore"), "node_modules/\n").unwrap();
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-m", "base"]);
        git(&repo, &["worktree", "add", "-b", "topic", "../work"]);
        for name in ["alpha", "beta"] {
            fs::write(work.join(name), name).unwrap();
            git(&work, &["add", "."]);
            git(&work, &["commit", "-m", name]);
        }
        let head = git(&work, &["rev-parse", "HEAD"]);
        fs::write(repo.join("other"), "other").unwrap();
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-m", "other"]);
        if mode == "squash" {
            git(&repo, &["merge", "--squash", "topic"]);
            git(&repo, &["commit", "-m", "combined"]);
        } else {
            git(&repo, &["branch", "copy", "topic"]);
            git(&repo, &["rebase", "main", "copy"]);
            git(&repo, &["switch", "main"]);
            git(&repo, &["merge", "--ff-only", "copy"]);
        }
        let policy = Policy::detect([1; 16], root, &repo).unwrap();
        let run = || {
            patrol::run(&state, &policy, root, true, || true)
                .unwrap()
                .join("\n")
        };
        for dir in [&work, &repo] {
            let dep = dir.join("node_modules/example");
            fs::create_dir_all(&dep).unwrap();
            fs::write(dep.join("index.js"), "same").unwrap();
        }
        let secret = work.join("node_modules/custom.env");
        fs::write(&secret, "unique").unwrap();
        age(&work);
        age(&repo.join(".git/worktrees"));
        let held = run();
        assert!(held.contains("忽略"), "{held}");
        assert!(secret.exists());
        fs::remove_file(secret).unwrap();
        age(&work);
        let result = run();
        assert!(result.contains("已移除"), "{mode} {result}");
        assert_eq!(git(&repo, &["rev-parse", "topic"]), head);
        assert_eq!(patrol::history(&state).unwrap()[0]["branchDeleted"], false);
        assert!(repo.join("node_modules/example/index.js").exists());
    }
}
