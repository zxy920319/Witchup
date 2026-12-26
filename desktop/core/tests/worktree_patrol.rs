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
use wumode_core::{
    reports::plan,
    worktrees::patrol::{self, Policy},
};

fn git(dir: &Path, args: &[&str]) -> String {
    let o = Command::new("git")
        .current_dir(dir)
        .env("GIT_COMMITTER_DATE", "1700000000 +0000")
        .env("GIT_AUTHOR_DATE", "1700000000 +0000")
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
                fs::create_dir(repo.join(".wumode")).unwrap();
                let marker = repo.join(".wumode/project.yaml");
                fs::write(&marker, "project_slug: test").unwrap();
                assert!(run(false).contains("等待巡检复核"));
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
fn saved_consent_round_trip() -> wumode_core::Result<()> {
    let state = tempfile::tempdir()?;
    let root = tempfile::tempdir()?;
    let dir = state.path();
    git(root.path(), &["init", "-b", "develop"]);
    git(root.path(), &["commit", "--allow-empty", "-m", "base"]);
    let id = wumode_core::saved::remember(dir, root.path())?;
    let mut cfg = plan::Config {
        roots: vec![plan::Rule { id, threshold: 30 }],
        limit: 20,
        delta: 50,
        persistent: true,
        ..Default::default()
    };
    let mut old = serde_json::to_value(&cfg)?;
    old.as_object_mut()
        .unwrap()
        .remove("recycle_reviewed_targets");
    old["recycle_local_merged"] = serde_json::json!(true);
    assert!(!serde_json::from_value::<plan::Config>(old.clone())?.recycle);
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

fn fixture() -> (
    tempfile::TempDir,
    Policy,
    std::path::PathBuf,
    std::path::PathBuf,
) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let repo = root.join("primary");
    let tree = root.join("work tree");
    let state = root.join("state");
    fs::create_dir(&state).unwrap();
    git(root, &["init", "-b", "main", "primary"]);
    git(&repo, &["commit", "--allow-empty", "-m", "base"]);
    git(&repo, &["worktree", "add", "-b", "models", "../work tree"]);
    fs::write(tree.join("asset.blend"), "fixture").unwrap();
    git(&tree, &["add", "."]);
    git(&tree, &["commit", "-m", "model"]);
    let p = Policy::detect([2; 16], root, &repo).unwrap();
    (tmp, p, tree, state)
}
#[test]
fn protections_pause_recheck_and_retry() {
    use patrol::review::*;
    let (tmp, p, tree, state) = fixture();
    git(&p.repo, &["merge", "--ff-only", "models"]);
    let sub = tree.join("assets");
    fs::create_dir(&sub).unwrap();
    age(&tree);
    age(&p.repo.join(".git/worktrees"));
    let run = || {
        patrol::run(&state, &p, tmp.path(), true, || true)
            .unwrap()
            .join("")
    };
    for path in [tmp.path(), tree.as_path(), sub.as_path()] {
        protect(&state, &[path.display().to_string()]).unwrap();
        assert!(run().contains("已保护"));
        let r = panel(&state).unwrap();
        assert_eq!(r["items"][0]["protected"], true);
        release(&state, r["rules"][0]["id"].as_str().unwrap()).unwrap();
        assert!(tree.exists());
    }
    assert!(patrol::run(&state, &p, tmp.path(), true, || false).is_err());
    let calls = Cell::new(0);
    let rows = patrol::run(&state, &p, tmp.path(), true, || {
        calls.set(calls.get() + 1);
        if calls.get() == 3 {
            protect(&state, &[tree.display().to_string()]).unwrap()
        }
        true
    })
    .unwrap();
    assert!(rows.join("").contains("已保护"), "{rows:?}");
    assert!(tree.exists());
    release(
        &state,
        panel(&state).unwrap()["rules"][0]["id"].as_str().unwrap(),
    )
    .unwrap();
    assert!(run().contains("已移除"));
    assert!(!run().contains("已移除"));
    assert_eq!(patrol::history(&state).unwrap().len(), 1);
}
#[test]
fn unique_assets_hold_and_reassess() {
    use patrol::review::*;
    let (tmp, p, tree, state) = fixture();
    fs::write(tree.join(".gitignore"), "*.png\n").unwrap();
    git(&tree, &["add", "."]);
    git(&tree, &["commit", "-m", "ignore"]);
    git(&p.repo, &["merge", "--ff-only", "models"]);
    let scan = || {
        patrol::run(&state, &p, tmp.path(), true, || true).unwrap();
        panel(&state).unwrap()
    };
    for i in 0..93 {
        fs::write(tree.join(format!("{i}.png")), "local").unwrap()
    }
    age(&tree);
    age(&p.repo.join(".git/worktrees"));
    let data = scan();
    let item = &data["items"][0];
    assert_eq!(item["pending"], true, "{data}");
    assert_eq!(item["facts"]["local"], 93);
    assert_eq!(item["facts"]["types"][0], serde_json::json!(["png", 93]));
    assert_eq!(new_alerts(&state).unwrap(), 1);
    assert_eq!(new_alerts(&state).unwrap(), 0);
    let token = item["token"].as_str().unwrap().to_string();
    hold(&state, &[token.clone()]).unwrap();
    assert_eq!(scan()["items"][0]["held"], true);
    fs::write(tree.join("new.blend"), "unique").unwrap();
    assert!(current(&state, &token).is_err());
    age(&tree);
    assert_eq!(scan()["items"][0]["pending"], true);
    assert!(tree.exists());
}
#[test]
#[ignore = "uses an installed local Ollama model on synthetic metadata"]
fn installed_local_explanation() {
    let (tmp, p, tree, state) = fixture();
    age(&tree);
    patrol::run(&state, &p, tmp.path(), false, || true).unwrap();
    let data = patrol::review::panel(&state).unwrap();
    let answer = patrol::review::explain(
        &state,
        data["items"][0]["token"].as_str().unwrap(),
        || true,
        |s| s.contains("blend") && s.contains("最近提交") && !s.contains(tree.to_str().unwrap()),
    )
    .unwrap();
    println!("{answer}");
    assert!(tree.exists());
    assert!(patrol::history(&state).unwrap().is_empty());
}

#[test]
fn explicit_feature_base_only() {
    let (tmp, p, tree, state) = fixture();
    git(&p.repo, &["switch", "-c", "feature/assets"]);
    git(&p.repo, &["config", "gitflow.branch.develop", "main"]);
    git(
        &p.repo,
        &[
            "worktree",
            "add",
            "-b",
            "batch-1",
            "../batch",
            "feature/assets",
        ],
    );
    let batch = tmp.path().join("batch");
    fs::write(batch.join("file"), "content").unwrap();
    git(&batch, &["add", "."]);
    git(&batch, &["commit", "-m", "batch"]);
    git(&p.repo, &["merge", "--no-ff", "--no-edit", "batch-1"]);
    git(&p.repo, &["merge", "--no-ff", "--no-edit", "models"]);
    age(&tree);
    age(&batch);
    age(&p.repo.join(".git/worktrees"));
    let r = patrol::run(&state, &p, tmp.path(), true, || true).unwrap();
    assert!(tree.exists(), "unproven base");
    assert!(!batch.exists(), "{r:?}");
    assert_eq!(git(&p.repo, &["branch", "--list", "batch-1"]), "");
    assert!(p.repo.join("file").exists());
    assert_eq!(
        git(&p.repo, &["branch", "--show-current"]),
        "feature/assets"
    );
}

#[test]
fn crash_after_git_remove_keeps_branch_and_intent() {
    const CHILD: &str = "WUMODE_SYNTHETIC_CRASH_WORKTREE";
    if let Some(base) = std::env::var_os(CHILD) {
        let root = Path::new(&base);
        assert_eq!(
            fs::read_to_string(root.join("test-only")).unwrap(),
            "interruption fixture"
        );
        let p = Policy::detect([2; 16], root, &root.join("primary")).unwrap();
        let _ = patrol::run(&root.join("state"), &p, root, true, || {
            if !root.join("work tree").exists() {
                std::process::exit(73)
            }
            true
        });
        panic!("fixture did not reach branch removal");
    }
    let (tmp, p, tree, state) = fixture();
    fs::write(tmp.path().join("test-only"), "interruption fixture").unwrap();
    git(&p.repo, &["merge", "--ff-only", "models"]);
    age(&tree);
    age(&p.repo.join(".git/worktrees"));
    let status = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "crash_after_git_remove_keeps_branch_and_intent"])
        .env(CHILD, tmp.path())
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(73));
    assert!(!tree.exists());
    patrol::run(&state, &p, tmp.path(), true, || true).unwrap();
    let history = patrol::history(&state).unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0]["pending"], true);
    assert!(
        history[0]["reconciliation"]
            .as_str()
            .unwrap()
            .contains("目录和 Git 登记已移除")
    );
    // The registration is gone but a leftover/reused directory exists.
    fs::create_dir(&tree).unwrap();
    fs::write(tree.join("keep"), "new data").unwrap();
    let reread = patrol::history(&state).unwrap();
    assert!(
        reread[0]["reconciliation"]
            .as_str()
            .unwrap()
            .contains("目录仍有残留")
    );
    patrol::run(&state, &p, tmp.path(), true, || true).unwrap();
    assert_eq!(fs::read_to_string(tree.join("keep")).unwrap(), "new data");
    assert_eq!(patrol::history(&state).unwrap().len(), 1);
    assert_eq!(
        git(
            &p.repo,
            &["branch", "--list", "--format=%(refname:short)", "models"]
        ),
        "models"
    );
}
#[test]
fn external_interpreter_holds_checkout() {
    use std::io::{BufRead, BufReader};
    use std::process::Stdio;
    let (tmp, p, tree, state) = fixture();
    git(&p.repo, &["merge", "--ff-only", "models"]);
    age(&tree);
    age(&p.repo.join(".git/worktrees"));
    let mut child = Command::new("python")
        .args([
            "-I",
            "-c",
            "import sys; print('ready',flush=True);sys.stdin.readline()",
        ])
        .current_dir(&tree)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    assert_eq!(line.trim(), "ready");
    let r = patrol::run(&state, &p, tmp.path(), true, || true);
    drop(child.stdin.take());
    child.wait().unwrap();
    assert!(tree.join("asset.blend").exists(), "{r:?}");
    assert_eq!(
        git(
            &p.repo,
            &["branch", "--list", "--format=%(refname:short)", "models"]
        ),
        "models"
    );
}
#[test]
fn moved_checkout_and_reused_path_are_protected() {
    use patrol::review::*;
    let (tmp, p, tree, state) = fixture();
    protect(&state, &[tree.display().to_string()]).unwrap();
    git(&p.repo, &["worktree", "move", "../work tree", "../moved"]);
    git(&p.repo, &["worktree", "add", "-b", "other", "../work tree"]);
    patrol::run(&state, &p, tmp.path(), false, || true).unwrap();
    let data = panel(&state).unwrap();
    let a = data["items"].as_array().unwrap();
    assert_eq!(a.len(), 2);
    assert!(a.iter().all(|r| r["protected"] == true), "{data}");
}

#[test]
fn uncertain_target_and_outside_registration_do_not_grant_deletion() {
    let (tmp, p, tree, state) = fixture();
    git(&p.repo, &["branch", "develop"]);
    let reason = Policy::detect([2; 16], tmp.path(), &p.repo).unwrap_err();
    age(&tree);
    patrol::review::unresolved(&state, tmp.path(), &p.repo, &reason).unwrap();
    let items = patrol::review::panel(&state).unwrap();
    assert_eq!(items["items"][0]["pending"], true, "{items}");
    patrol::review::unresolved(&state, &p.repo, &p.repo, &reason).unwrap();
    let items = patrol::review::panel(&state).unwrap();
    let row = &items["items"][0];
    assert_eq!(row["registration"], true);
    assert!(row["facts"].is_null());
    assert!(patrol::review::current(&state, row["token"].as_str().unwrap()).is_err());
    assert!(tree.exists());
}

#[test]
fn scoped_assessment_and_two_roots_never_widen_deletion() {
    let (tmp, p, tree, state) = fixture();
    git(&p.repo, &["merge", "--ff-only", "models"]);
    age(&tree);
    age(&p.repo.join(".git/worktrees"));
    patrol::run_scoped(&state, &p, tmp.path(), false, None, &[], true, || true).unwrap();
    let items = patrol::review::panel(&state).unwrap();
    assert_eq!(items["items"][0]["eligible"], true, "{items}");
    assert!(tree.exists());
    assert!(patrol::history(&state).unwrap().is_empty());
    let roots = [tree.canonicalize().unwrap()];
    patrol::run_scoped(&state, &p, &p.repo, true, None, &roots, true, || true).unwrap();
    let items = patrol::review::panel(&state).unwrap();
    assert!(
        items["items"][0]["reason"]
            .as_str()
            .unwrap()
            .contains("另一个常用目录"),
        "{items}"
    );
    assert_eq!(items["items"][0]["eligible"], false);
    assert!(tree.exists());
    patrol::review::finish_scan(&state, &[], serde_json::json!({"time":1})).unwrap();
    assert_eq!(
        patrol::review::panel(&state).unwrap()["items"],
        serde_json::json!([])
    );
}
#[test]
fn missing_origin_head_uses_unique_tracking_pair() {
    let (tmp, p, tree, state) = fixture();
    git(
        &p.repo,
        &["remote", "add", "origin", "https://example.invalid/repo"],
    );
    git(
        &p.repo,
        &["update-ref", "refs/remotes/origin/main", "models"],
    );
    git(
        &p.repo,
        &["branch", "--set-upstream-to=origin/main", "main"],
    );
    git(&p.repo, &["switch", "-c", "other"]);
    let policy = Policy::detect([2; 16], tmp.path(), &p.repo).unwrap();
    assert_eq!(policy.target, "main");
    fs::write(tree.join(".gitignore"), "textures/\n").unwrap();
    age(&tree);
    patrol::run_scoped(&state, &policy, tmp.path(), false, None, &[], true, || true).unwrap();
    let item = patrol::review::panel(&state).unwrap();
    assert!(
        item["items"][0]["merge"]
            .as_str()
            .unwrap()
            .contains("origin/main")
    );
    assert_ne!(item["items"][0]["eligible"], true);
    git(&p.repo, &["branch", "develop"]);
    assert!(Policy::detect([2; 16], tmp.path(), &p.repo).is_err());
}
#[test]
#[ignore = "uses only synthetic project metadata and local Ollama"]
fn installed_project_advice() {
    let (tmp, p, tree, state) = fixture();
    git(
        &p.repo,
        &["worktree", "add", "-b", "codex/wi059-art", "../art"],
    );
    let other = tmp.path().join("art");
    fs::write(other.join("README.md"), "private document body").unwrap();
    git(&other, &["add", "."]);
    git(&other, &["commit", "-m", "add textures"]);
    age(&tree);
    age(&other);
    patrol::run(&state, &p, tmp.path(), false, || true).unwrap();
    let data = patrol::review::panel(&state).unwrap();
    let tokens: Vec<_> = data["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["token"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(tokens.len(), 2);
    let answer = patrol::review::explain_group(
        &state,
        &tokens,
        || true,
        |s| {
            s.contains("WI-059")
                && s.contains("README.md")
                && s.contains("add textures")
                && !s.contains("private document body")
        },
    )
    .unwrap();
    assert!(answer["answer"]["limits"].is_string());
    assert!(other.exists() && tree.exists());
    assert!(patrol::history(&state).unwrap().is_empty());
}

#[test]
fn generated_only_auto_and_manual_review() {
    use patrol::review::*;
    for auto in [true, false] {
        let (tmp, p, tree, state) = fixture();
        for (name, data) in [
            (".gitignore", "target/\ndist/\nnode_modules/\n*.png\n"),
            ("package.json", r#"{"scripts":{"build":"vite build"}}"#),
            ("package-lock.json", "{}"),
            ("Cargo.toml", "[workspace]"),
            ("README.md", "ok"),
            ("script.py", "ok"),
        ] {
            fs::write(tree.join(name), data).unwrap();
        }
        git(&tree, &["add", "."]);
        git(&tree, &["commit", "-m", "project"]);
        if auto {
            git(&p.repo, &["merge", "--ff-only", "models"]);
        }
        for name in [
            "target/CACHEDIR.TAG",
            "target/debug/example.exe",
            "node_modules/demo/package.json",
            "dist/index.js",
        ] {
            let file = tree.join(name);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, "{}").unwrap();
        }
        if !auto {
            fs::write(tree.join("logo.png"), "unique").unwrap();
        } else {
            fs::write(tree.join("dist/unique.py"), "local only").unwrap();
            age(&tree);
            age(&p.repo.join(".git/worktrees"));
            patrol::run(&state, &p, tmp.path(), true, || true).unwrap();
            assert!(tree.join("dist/unique.py").exists());
            fs::remove_file(tree.join("dist/unique.py")).unwrap();
        }
        age(&tree);
        age(&p.repo.join(".git/worktrees"));
        let run = || {
            patrol::run(&state, &p, tmp.path(), auto, || true)
                .unwrap()
                .join("")
        };
        let result = run();
        if auto {
            assert!(!tree.exists(), "{result}");
            continue;
        }
        let row = panel(&state).unwrap()["items"][0].clone();
        assert_eq!(row["outputs"].as_array().unwrap().len(), 3, "{row}");
        let token = row["token"].as_str().unwrap();
        assert!(!manual(&state, token, false, || true, |_| false).unwrap());
        assert!(manual(&state, token, true, || true, |_| true).unwrap());
        assert!(
            tree.join("logo.png").exists()
                && tree.join("script.py").exists()
                && !tree.join("target").exists()
        );
        age(&tree);
        run();
        let data = panel(&state).unwrap();
        let id = data["items"][0]["token"].as_str().unwrap();
        assert!(
            manual(
                &state,
                id,
                false,
                || true,
                |_| {
                    fs::write(tree.join("extra.md"), "new").unwrap();
                    true
                }
            )
            .is_err()
        );
        assert!(tree.exists());
        age(&tree);
        run();
        let data = panel(&state).unwrap();
        assert!(
            manual(
                &state,
                data["items"][0]["token"].as_str().unwrap(),
                false,
                || true,
                |msg| msg.contains("logo.png")
            )
            .unwrap()
        );
        assert!(!tree.exists());
        assert_eq!(patrol::history(&state).unwrap()[0]["manual"], true);
        git(&p.repo, &["rev-parse", "models"]);
    }
}

fn old_workspace(p: &Path) {
    if p.is_dir() {
        for f in fs::read_dir(p).unwrap() {
            old_workspace(&f.unwrap().path());
        }
    }
    File::options()
        .access_mode(FILE_WRITE_ATTRIBUTES)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(p)
        .unwrap()
        .set_modified(SystemTime::now() - Duration::from_secs(9 * 86400))
        .unwrap();
}
#[test]
fn workspace_rejects_replaced_shared_and_busy_files() {
    for (folder, filename) in [
        (".pytest_cache", "CACHEDIR.TAG"),
        ("__pycache__", "data.cpython-312.pyc"),
    ] {
        use patrol::review::*;
        let (tmp, p, _, state) = fixture();
        fs::write(p.repo.join("data.py"), "pass").unwrap();
        let dir = p.repo.join(folder);
        fs::create_dir(&dir).unwrap();
        let file = dir.join(filename);
        fs::write(&file, "first").unwrap();
        old_workspace(&dir);
        let read = || {
            workspace::scan(&state, std::slice::from_ref(&p.repo), false, || true).unwrap();
            panel(&state).unwrap()["items"].clone()
        };
        let row = read()[0].clone();
        assert_eq!(row["eligible"], true);
        let times = [&file, &dir].map(|p| p.metadata().unwrap().modified().unwrap());
        fs::rename(&file, tmp.path().join("original")).unwrap();
        fs::write(&file, "other").unwrap();
        for (p, time) in [&file, &dir].into_iter().zip(times) {
            File::options()
                .access_mode(FILE_WRITE_ATTRIBUTES)
                .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
                .open(p)
                .unwrap()
                .set_modified(time)
                .unwrap();
        }
        assert!(workspace::selected(&state, &row, &|| true).is_err());
        let row = read()[0].clone();
        let busy = File::options()
            .read(true)
            .share_mode(0)
            .open(&file)
            .unwrap();
        assert!(workspace::selected(&state, &row, &|| true).is_err());
        drop(busy);
        let outside = tmp.path().join("shared");
        fs::hard_link(&file, &outside).unwrap();
        assert!(workspace::selected(&state, &row, &|| true).is_err());
        assert!(
            !read()
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["eligible"] == true)
        );
        assert_eq!(fs::read_to_string(file).unwrap(), "other");
        assert_eq!(fs::read_to_string(outside).unwrap(), "other");
        assert!(patrol::history(&state).unwrap().is_empty());
    }
}

#[test]
fn patrol_retains_shared_checkout_files() {
    let (tmp, p, tree, state) = fixture();
    git(&p.repo, &["merge", "--ff-only", "models"]);
    let outside = p.repo.join("local-copy");
    fs::hard_link(tree.join("asset.blend"), &outside).unwrap();
    age(&tree);
    age(&p.repo.join(".git/worktrees"));
    let notes = patrol::run(&state, &p, tmp.path(), true, || true).unwrap();
    assert!(tree.join("asset.blend").exists(), "{notes:?}");
    assert_eq!(fs::read_to_string(outside).unwrap(), "fixture");
    assert!(patrol::history(&state).unwrap().is_empty());
}

#[test]
fn batch_stops_on_a_second_edit_to_an_already_dirty_primary() {
    use patrol::review::*;
    let (_tmp, p, _, state) = fixture();
    fs::write(p.repo.join(".gitignore"), ".pytest_cache/\n").unwrap();
    let note = p.repo.join("note");
    fs::write(&note, "committed").unwrap();
    git(&p.repo, &["add", "."]);
    git(&p.repo, &["commit", "-m", "base"]);
    fs::write(&note, "existing edit").unwrap();
    for n in ["one", "two", "three"] {
        let dir = p.repo.join(n).join(".pytest_cache");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("CACHEDIR.TAG"), "tmp").unwrap();
        old_workspace(&dir);
    }
    workspace::scan(&state, std::slice::from_ref(&p.repo), false, || true).unwrap();
    let items = panel(&state).unwrap()["items"].clone();
    assert_eq!(items.as_array().unwrap().len(), 3);
    let clean = |i: usize| workspace::selected(&state, &items[i], &|| true);
    patrol::cleanup_task(true, || {
        clean(0).unwrap();
        fs::write(&note, "second edit while still dirty").unwrap();
        let err = clean(1).unwrap_err().to_string();
        assert!(err.contains("note") && err.contains("git status"), "{err}");
        assert!(clean(2).unwrap_err().to_string().contains("本批已停止"));
    });
    let row = patrol::history(&state).unwrap();
    assert_eq!(row.len(), 1);
    assert_eq!(row[0]["baseline"]["branch"], "main");
    for i in [1, 2] {
        assert!(
            Path::new(items[i]["path"].as_str().unwrap())
                .join("CACHEDIR.TAG")
                .exists()
        );
    }
    assert_eq!(
        fs::read_to_string(note).unwrap(),
        "second edit while still dirty"
    );
}

#[test]
fn interrupted_long_cache_never_replays_even_after_rescan() {
    use patrol::review::*;
    const CHILD: &str = "WUMODE_DISPOSABLE_LONG_CACHE";
    if let Some(base) = std::env::var_os(CHILD) {
        let state = Path::new(&base).join("state");
        assert_eq!(
            fs::read_to_string(Path::new(&base).join("marker")).unwrap(),
            "interruption fixture"
        );
        let row = panel(&state).unwrap()["items"][0].clone();
        let dir = Path::new(row["path"].as_str().unwrap());
        workspace::selected(&state, &row, &|| {
            if fs::read_dir(dir).unwrap().count() == 1 {
                std::process::exit(74);
            }
            true
        })
        .unwrap();
        panic!("no interruption");
    }
    let (tmp, p, _, state) = fixture();
    fs::write(tmp.path().join("marker"), "interruption fixture").unwrap();
    let dir = p
        .repo
        .join("x".repeat(115))
        .join("y".repeat(115))
        .join(".pytest_cache");
    fs::create_dir_all(&dir).unwrap();
    for n in ["CACHEDIR.TAG", "sample"] {
        fs::write(dir.join(n), "data").unwrap();
    }
    old_workspace(&dir);
    let scan =
        |execute| workspace::scan(&state, std::slice::from_ref(&p.repo), execute, || true).unwrap();
    scan(false);
    assert_eq!(panel(&state).unwrap()["items"][0]["eligible"], true);
    let child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "interrupted_long_cache_never_replays_even_after_rescan",
        ])
        .env(CHILD, tmp.path())
        .status()
        .unwrap();
    assert_eq!(child.code(), Some(74));
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
    old_workspace(&dir);
    for _ in 0..2 {
        let notes = scan(true);
        assert!(notes.join("").contains("禁止重复处理"), "{notes:?}");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        let history = patrol::history(&state).unwrap();
        assert_eq!(history.len(), 1);
        assert!(
            history[0]["reconciliation"]
                .as_str()
                .unwrap()
                .contains("部分清理")
        );
    }
}

#[test]
fn edit_after_checkout_removal_retains_branch_and_stops_batch() {
    let (tmp, p, tree, state) = fixture();
    git(&p.repo, &["merge", "--ff-only", "models"]);
    age(&tree);
    age(&p.repo.join(".git/worktrees"));
    let changed = Cell::new(false);
    let result = patrol::cleanup_task(false, || {
        patrol::run(&state, &p, tmp.path(), true, || {
            if !tree.exists() && !changed.replace(true) {
                fs::write(p.repo.join("asset.blend"), "user edit").unwrap();
            }
            true
        })
    })
    .unwrap();
    assert!(changed.get());
    assert!(result.join("").contains("主仓库变化"), "{result:?}");
    assert_eq!(git(&p.repo, &["branch", "--list", "models"]), "models");
    assert_eq!(
        fs::read_to_string(p.repo.join("asset.blend")).unwrap(),
        "user edit"
    );
    assert_eq!(patrol::history(&state).unwrap()[0]["pending"], true);
}

#[test]
fn workspace_copies_caches_and_manual_decision() {
    use patrol::review::*;
    let (_tmp, p, _, state) = fixture();
    let repo = &p.repo;
    for (name, content) in [
        (".gitignore", "target/\nartifacts/\n__pycache__/\n"),
        ("Cargo.toml", "[workspace]"),
        ("Cargo.lock", "lock"),
        ("README.md", "known\n"),
        ("verify.cjs", "--user-data-dir browser-profile"),
    ] {
        fs::write(repo.join(name), content).unwrap();
    }
    git(repo, &["add", "."]);
    git(repo, &["commit", "-m", "project"]);
    let copy = repo.join("target/example-check");
    let unknown = repo.join("target/custom-check");
    for f in [&copy, &unknown] {
        fs::create_dir_all(f).unwrap();
        for name in ["Cargo.toml", "Cargo.lock", "README.md"] {
            fs::copy(repo.join(name), f.join(name)).unwrap();
        }
    }
    fs::write(copy.join("README.md"), "known\r\n").unwrap();
    let active = repo.join("artifacts/candidate-123");
    fs::create_dir_all(&active).unwrap();
    for name in ["Cargo.toml", "Cargo.lock", "README.md"] {
        fs::copy(repo.join(name), active.join(name)).unwrap();
    }
    fs::write(
        repo.join("artifacts/candidate.json"),
        serde_json::json!({"candidate":active}).to_string(),
    )
    .unwrap();
    old_workspace(&active);
    fs::write(unknown.join("local.py"), "local").unwrap();
    let cache = repo.join("__pycache__");
    fs::create_dir(&cache).unwrap();
    fs::write(repo.join("tool.py"), "source").unwrap();
    fs::write(cache.join("tool.cpython-312.pyc"), "cache").unwrap();
    let browser = repo.join("artifacts/browser-profile");
    fs::create_dir_all(browser.join("Default")).unwrap();
    fs::write(browser.join("Local State"), "{}").unwrap();
    let roots = vec![repo.clone(), repo.clone()];
    let scan = |execute| workspace::scan(&state, &roots, execute, || true).unwrap();
    scan(false);
    assert!(
        panel(&state).unwrap()["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["eligible"] != true)
    );
    for d in [&copy, &unknown, &cache, &browser] {
        old_workspace(d)
    }
    scan(false);
    let v = panel(&state).unwrap();
    assert_eq!(v["items"].as_array().unwrap().len(), 4, "{v}");
    assert_eq!(
        v["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|v| v["eligible"] == true)
            .count(),
        3,
        "{v}"
    );
    protect(
        &state,
        &[cache
            .display()
            .to_string()
            .trim_start_matches(r"\\?\")
            .to_string()],
    )
    .unwrap();
    let res = scan(true);
    assert!(!copy.exists() && !browser.exists(), "{res:?}");
    assert!(active.exists() && unknown.exists() && cache.exists());
    let v = panel(&state).unwrap();
    let t = v["items"][0]["token"].as_str().unwrap();
    assert!(manual(&state, t, true, || true, |_| true).is_err());
    assert!(!manual(&state, t, false, || true, |_| false).unwrap());
    assert!(
        manual(
            &state,
            t,
            false,
            || true,
            |_| {
                fs::write(unknown.join("new"), "new").unwrap();
                true
            }
        )
        .is_err()
    );
    assert!(unknown.join("new").exists());
    old_workspace(&unknown);
    scan(false);
    let v = panel(&state).unwrap();
    assert!(
        manual(
            &state,
            v["items"][0]["token"].as_str().unwrap(),
            false,
            || true,
            |_| true
        )
        .unwrap()
    );
    assert!(!unknown.exists());
    assert_eq!(patrol::history(&state).unwrap().len(), 3);
}
#[test]
fn fresh_merge_cools_down_even_with_old_files() {
    let (tmp, p, tree, state) = fixture();
    let r = Command::new("git")
        .current_dir(&p.repo)
        .args(["merge", "--ff-only", "models"])
        .output()
        .unwrap();
    assert!(r.status.success());
    age(&tree);
    age(&p.repo.join(".git/worktrees"));
    let notes = patrol::run(&state, &p, tmp.path(), true, || true).unwrap();
    assert!(tree.exists() && notes.join("").contains("24"), "{notes:?}");
}

#[test]
fn recorded_merges_still_hold_reverted_paths_and_nested_secrets() {
    for case in ["revert", "secret"] {
        let (tmp, p, tree, state) = fixture();
        git(&p.repo, &["merge", "--ff-only", "models"]);
        if case == "revert" {
            git(&p.repo, &["revert", "--no-edit", "HEAD"]);
        } else {
            fs::write(p.repo.join(".git/info/exclude"), "tmp/\n").unwrap();
            fs::create_dir(tree.join("tmp")).unwrap();
            fs::write(tree.join("tmp/.env.local"), "fixture").unwrap();
        }
        age(&tree);
        age(&p.repo.join(".git/worktrees"));
        let notes = patrol::run(&state, &p, tmp.path(), true, || true).unwrap();
        assert!(tree.join("asset.blend").is_file(), "{notes:?}");
        assert_eq!(
            git(&p.repo, &["rev-parse", "models"]),
            git(&tree, &["rev-parse", "HEAD"])
        );
        assert!(patrol::history(&state).unwrap().is_empty());
        assert_eq!(
            patrol::review::panel(&state).unwrap()["items"][0]["pending"],
            true,
            "{notes:?}"
        );
    }
}

fn rust_sample(root: &Path) -> (std::path::PathBuf, std::path::PathBuf) {
    fs::write(root.join("Cargo.toml"), "[workspace]").unwrap();
    fs::write(root.join("Cargo.lock"), "version = 4").unwrap();
    let target = root.join("target");
    let session = target.join(
        "debug/incremental/sample-123456789abcd/s-hpeuinmc5a-0oqubht-4czrsec0waezcbib13qjjwefx",
    );
    let build = target.join("debug/build/sample/0123456789abcdef");
    for d in [&session, &build.join("fingerprint"), &build.join("out")] {
        fs::create_dir_all(d).unwrap();
    }
    fs::write(target.join(".rustc_info.json"), "{}").unwrap();
    for f in ["dep-graph.bin", "query-cache.bin", "work-products.bin"] {
        fs::write(session.join(f), vec![42u8; 8192]).unwrap()
    }
    for f in [
        "fingerprint/invoked.timestamp",
        "fingerprint/lib-sample.json",
        "fingerprint/lib-sample",
        "out/sample.d",
        "out/libsample.rlib",
    ] {
        fs::write(build.join(f), vec![1u8; 8192]).unwrap()
    }
    old_workspace(&target);
    (session, build)
}

#[test]
fn workspace_rust_missing_registration_is_read_only() {
    use patrol::review::*;
    let (tmp, p, tree, state) = fixture();
    let (session, _) = rust_sample(&tree);
    let dot = fs::read(tree.join(".git")).unwrap();
    fs::rename(&p.repo, tmp.path().join("moved")).unwrap();
    workspace::scan(&state, &[tree.clone(), tree.clone()], true, || true).unwrap();
    let view = panel(&state).unwrap();
    let rows = view["items"].as_array().unwrap();
    assert_eq!(rows.len(), 2, "{view}");
    for r in rows {
        assert!(r["reason"].as_str().unwrap().contains("Git"));
        assert_eq!(r["facts"]["estimate"], 0);
        assert!(r["facts"]["singleBytes"].as_u64().unwrap() > 0);
        assert!(r["eligible"] == false && r["pending"] == false);
        assert!(workspace::selected(&state, r, &|| true).is_err());
    }
    assert_eq!(fs::read(tree.join(".git")).unwrap(), dot);
    assert!(session.join("query-cache.bin").exists());
}

#[test]
fn workspace_rust_selective_clean_and_measure() {
    use patrol::review::*;
    let (_tmp, p, _, state) = fixture();
    let repo = &p.repo;
    let copy = repo.join("target/rehearse-cache");
    fs::create_dir_all(&copy).unwrap();
    let (session, build) = rust_sample(&copy);
    let other = build.parent().unwrap().join("fedcba9876543210");
    fs::create_dir_all(other.join("out")).unwrap();
    fs::write(other.join("out/user.rs"), "keep").unwrap();
    let shared = session.join("metadata.rmeta");
    fs::hard_link(other.join("out/user.rs"), &shared).unwrap();
    old_workspace(&copy);
    let roots = [repo.clone(), repo.join("target")];
    workspace::scan(&state, &roots, true, || true).unwrap();
    let view = panel(&state).unwrap();
    let rows = view["items"].as_array().unwrap();
    assert_eq!(rows.len(), 2, "{view}");
    assert!(session.join("query-cache.bin").exists());
    for r in rows {
        assert!(r["eligible"] == true && r["pending"] == false, "{r}");
        let facts = &r["facts"];
        assert!(facts["estimate"].as_u64().unwrap() > 0);
        assert_eq!(facts["shared"], 1);
        assert_eq!(facts["retained"], 1);
        assert_eq!(facts["singleBytes"], facts["estimate"]);
        workspace::selected(&state, r, &|| true).unwrap();
        assert!(workspace::selected(&state, r, &|| true).is_err());
    }
    assert!(
        panel(&state).unwrap()["items"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert!(
        !session.join("query-cache.bin").exists() && !build.join("out/libsample.rlib").exists()
    );
    assert!(
        shared.exists() && other.join("out/user.rs").exists() && copy.join("Cargo.toml").exists()
    );
    let history = patrol::history(&state).unwrap();
    assert_eq!(history.len(), 2);
    assert!(
        history
            .iter()
            .all(|r| r["freed"].is_number() && r["pending"] == false)
    );
}

#[test]
fn workspace_rust_rechecks_changes_and_protection() {
    use patrol::review::*;
    let (_tmp, p, _, state) = fixture();
    let repo = &p.repo;
    let (session, build) = rust_sample(repo);
    let scan = || {
        workspace::scan(&state, std::slice::from_ref(repo), false, || true).unwrap();
        panel(&state).unwrap()
    };
    let original = scan();
    let rows = original["items"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    let inc = rows
        .iter()
        .find(|r| r["branch"] == "Rust 增量缓存")
        .unwrap();
    let out = rows
        .iter()
        .find(|r| r["branch"] == "Rust 构建输出")
        .unwrap();
    let added = build.join("out/local.rs");
    fs::write(&added, "unique").unwrap();
    old_workspace(&repo.join("target"));
    assert!(workspace::selected(&state, out, &|| true).is_err());
    let object = session.join("query-cache.bin");
    fs::hard_link(&object, repo.join("extra")).unwrap();
    assert!(workspace::selected(&state, inc, &|| true).is_err());
    let view = scan();
    assert!(
        view["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["eligible"] == false),
        "{view}"
    );
    assert!(added.exists() && object.exists());
    git(repo, &["add", "-f", "target"]);
    assert!(
        scan()["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["reason"].as_str().unwrap().contains("Git"))
    );
    protect(&state, &[inc["path"].as_str().unwrap().to_owned()]).unwrap();
    assert!(workspace::selected(&state, inc, &|| true).is_err());
}

#[test]
fn workspace_rust_registration_conflict_and_busy_profile() {
    use patrol::review::*;
    let (tmp, p, tree, state) = fixture();
    let (session, _) = rust_sample(&tree);
    let roots = [tmp.path().to_owned()];
    let scan = || {
        workspace::scan(&state, &roots, false, || true).unwrap();
        panel(&state).unwrap()
    };
    let view = scan();
    let r = view["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["branch"] == "Rust 增量缓存")
        .unwrap();
    assert_eq!(r["eligible"], true, "{view}");
    let lock = File::options()
        .write(true)
        .create_new(true)
        .share_mode(0)
        .open(tree.join("target/debug/.cargo-build-lock"))
        .unwrap();
    assert!(workspace::selected_scoped(&state, r, tmp.path(), &|| true).is_err());
    drop(lock);
    let dot = fs::read_to_string(tree.join(".git")).unwrap();
    let registration = Path::new(dot.trim().strip_prefix("gitdir: ").unwrap());
    assert!(
        registration
            .canonicalize()
            .unwrap()
            .starts_with(p.repo.canonicalize().unwrap())
    );
    fs::write(registration.join("gitdir"), "D:/missing/.git").unwrap();
    assert!(workspace::selected_scoped(&state, r, tmp.path(), &|| true).is_err());
    assert!(
        scan()["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["eligible"] == false)
    );
    assert!(session.join("query-cache.bin").exists());
}

#[test]
fn workspace_rust_recent_requires_manual_selection_and_unknown_is_retained() {
    use patrol::review::*;
    let (_tmp, p, _, state) = fixture();
    let (session, unit) = rust_sample(&p.repo);
    let file = session.join("query-cache.bin");
    fs::write(&file, b"new work").unwrap();
    fs::write(unit.join("out/other.exe"), b"unrelated").unwrap();
    old_workspace(&p.repo.join("target/debug/build"));
    workspace::scan(&state, &[p.repo], true, || true).unwrap();
    let snapshot = panel(&state).unwrap();
    let rows = snapshot["items"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    let recent = rows
        .iter()
        .find(|r| r["branch"] == "Rust 增量缓存")
        .unwrap();
    let unknown = rows
        .iter()
        .find(|r| r["branch"] == "Rust 构建输出")
        .unwrap();
    assert!(recent["eligible"] == true && recent["manualOnly"] == true);
    assert!(unknown["eligible"] == false && unknown["facts"]["estimate"] == 0);
    assert!(patrol::cleanup_task(false, || workspace::selected(&state, recent, &|| true)).is_err());
    assert!(file.exists() && unit.join("out/other.exe").exists());
    patrol::cleanup_task(true, || workspace::selected(&state, recent, &|| true)).unwrap();
    assert!(!file.exists() && unit.join("out/other.exe").exists());
}

#[test]
fn rust_manual_filters_busy_units_and_retries_only_index_refresh() {
    use patrol::review::*;
    let (_tmp, p, _, state) = fixture();
    let (session, _) = rust_sample(&p.repo);
    let sibling = session.with_file_name("s-hpeuinmc5a-0oqubht-4czrsec0waezcbib13qjjwefy");
    fs::create_dir(&sibling).unwrap();
    for file in ["dep-graph.bin", "query-cache.bin", "work-products.bin"] {
        fs::copy(session.join(file), sibling.join(file)).unwrap();
    }
    let busy = File::options()
        .read(true)
        .share_mode(0)
        .open(sibling.join("query-cache.bin"))
        .unwrap();
    let scan = || {
        workspace::scan(&state, std::slice::from_ref(&p.repo), false, || true).unwrap();
        panel(&state).unwrap()["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["branch"] == "Rust 增量缓存")
            .unwrap()
            .clone()
    };
    let row = scan();
    assert_eq!(row["facts"]["busyUnits"], 1, "{row}");
    assert_eq!(row["facts"]["idleUnits"], 1);
    assert_eq!(row["facts"]["selectedFiles"], 3);
    let apply = |row: &serde_json::Value| {
        patrol::cleanup_task(true, || workspace::selected(&state, row, &|| true))
    };
    let index = p.repo.join(".git/index");
    let copy = index.with_file_name("index-copy");
    fs::copy(&index, &copy).unwrap();
    fs::rename(copy, index).unwrap();
    let mut stale = row.clone();
    stale["token"] = serde_json::json!("unconfirmed");
    assert!(apply(&stale).is_err());
    apply(&row).unwrap();
    assert!(apply(&row).is_err());
    assert!(!session.join("query-cache.bin").exists());
    assert!(sibling.join("query-cache.bin").exists());
    let history = patrol::history(&state).unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0]["retried"], true);
    drop(busy);
    let new = scan();
    fs::write(sibling.join("query-cache.bin"), b"changed").unwrap();
    assert!(apply(&new).is_err());
    assert!(sibling.join("dep-graph.bin").exists());
}

#[test]
#[ignore = "uses the installed Rust toolchain on a disposable offline project"]
fn workspace_rust_real_build_roundtrip() {
    use patrol::review::*;
    let (_tmp, p, _, state) = fixture();
    let repo = &p.repo;
    fs::write(
        repo.join("Cargo.toml"),
        "[package]\nname=\"cachetrial\"\nversion=\"0.1.0\"\nedition=\"2024\"\n",
    )
    .unwrap();
    fs::create_dir(repo.join("src")).unwrap();
    fs::write(repo.join("src/lib.rs"), "pub fn answer() -> u32 {42}\n").unwrap();
    let build = || {
        let output = Command::new("cargo")
            .args(["build", "--offline", "--target-dir", "target"])
            .env("CARGO_INCREMENTAL", "1")
            .current_dir(repo)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    build();
    // Exercise the just-built project without aging it artificially.
    workspace::scan(&state, std::slice::from_ref(repo), false, || true).unwrap();
    let snap = panel(&state).unwrap();
    let rows = snap["items"].as_array().unwrap();
    assert!(
        rows.iter()
            .any(|r| r["eligible"] == true && r["branch"] == "Rust 增量缓存"),
        "{snap}"
    );
    for row in rows.iter().filter(|r| r["eligible"] == true) {
        assert_eq!(row["manualOnly"], true);
        patrol::cleanup_task(true, || workspace::selected(&state, row, &|| true)).unwrap();
    }
    let src = repo.join("src/lib.rs");
    let unchanged = fs::read(&src).unwrap();
    // Force Cargo to invoke rustc again, even if the prior .rlib survived.
    fs::write(&src, &unchanged).unwrap();
    build();
    assert!(repo.join("target/debug/libcachetrial.rlib").is_file());
    assert_eq!(
        fs::read_to_string(repo.join("src/lib.rs")).unwrap(),
        "pub fn answer() -> u32 {42}\n"
    );
}

#[test]
fn workspace_rust_renamed_parent_uses_reciprocal_index() {
    use patrol::review::*;
    let (tmp, p, _, state) = fixture();
    git(&p.repo, &["worktree", "add", "-b", "nested", "nested"]);
    rust_sample(&p.repo.join("nested"));
    git(&p.repo.join("nested"), &["add", "-f", "target/debug/build"]);
    let new = tmp.path().join("renamed");
    fs::rename(&p.repo, &new).unwrap();
    let dir = new.join("nested");
    let marker = fs::read(dir.join(".git")).unwrap();
    let back = new.join(".git/worktrees/nested/gitdir");
    let original = fs::read(&back).unwrap();
    workspace::scan(&state, std::slice::from_ref(&new), false, || true).unwrap();
    let panel = panel(&state).unwrap();
    assert!(
        panel["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["branch"] == "Rust 构建输出"
                && v["eligible"] == false
                && v["reason"].as_str().unwrap_or("").contains("跟踪"))
    );
    let row = panel["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["branch"] == "Rust 增量缓存")
        .unwrap();
    assert!(row["eligible"] == true && row["moved"] == true, "{row}");
    fs::write(&back, "unrelated").unwrap();
    assert!(workspace::selected_scoped(&state, row, &new, &|| true).is_err());
    fs::write(&back, &original).unwrap();
    workspace::selected_scoped(&state, row, &new, &|| true).unwrap();
    assert_eq!(fs::read(dir.join(".git")).unwrap(), marker);
    assert_eq!(fs::read(&back).unwrap(), original);
    assert!(dir.join("Cargo.toml").exists());
    assert!(!dir.join("target/debug/incremental/sample-123456789abcd/s-hpeuinmc5a-0oqubht-4czrsec0waezcbib13qjjwefx/query-cache.bin").exists());
}

#[test]
fn workspace_selective_go_python_npm_and_personal_profile() {
    use patrol::review::*;
    let (_tmp, p, _, state) = fixture();
    let repo = &p.repo;
    let go = repo.join("tmp/go-build");
    let py = repo.join("lib/__pycache__");
    let node = repo.join("ui/node_modules");
    let browser = repo.join("artifacts/browser-profile");
    for d in [
        go.join("aa"),
        py.clone(),
        node.join("demo"),
        browser.join("Default"),
    ] {
        fs::create_dir_all(d).unwrap();
    }
    fs::write(repo.join("test.js"), "--user-data-dir browser-profile").unwrap();
    fs::write(browser.join("Default/Bookmarks"), "personal").unwrap();
    fs::write(browser.join("Local State"), "{}").unwrap();
    fs::write(
        go.join("README"),
        "cached build artifacts from the Go build system",
    )
    .unwrap();
    let object = go.join("aa").join(format!("{}-d", "a".repeat(64)));
    fs::write(&object, "cached").unwrap();
    fs::write(go.join("aa/keep"), "keep").unwrap();
    fs::write(py.join("../sample.py"), "pass").unwrap();
    let bytecode = py.join("sample.cpython-312.pyc");
    fs::write(&bytecode, "compiled").unwrap();
    fs::write(py.join("orphan.cpython-312.pyc"), "keep").unwrap();
    let lock = r#"{"lockfileVersion":3,"packages":{"":{},"node_modules/demo":{"integrity":"sha512-test","resolved":"https://example.test/demo","version":"1.0.0"}}}"#;
    fs::write(node.join("../package.json"), "{}").unwrap();
    fs::write(node.join("../package-lock.json"), lock).unwrap();
    fs::write(node.join(".package-lock.json"), lock).unwrap();
    fs::write(node.join("demo/package.json"), r#"{"version":"1.0.0"}"#).unwrap();
    for dir in [&node, &py, &go, &browser] {
        old_workspace(dir)
    }
    let roots = [repo.clone(), repo.join("ui")];
    let scan = || {
        workspace::scan(&state, &roots, true, || true).unwrap();
        panel(&state).unwrap()
    };
    let v = scan();
    let rows = v["items"].as_array().unwrap();
    assert_eq!(rows.len(), 3, "{v}");
    assert!(
        rows.iter()
            .all(|r| r["cache"] == true && r["pending"] == false && r["eligible"] == true),
        "{v}"
    );
    assert!(object.exists() && bytecode.exists() && node.join("demo/package.json").exists());
    let npm = rows.iter().find(|r| r["kind"] == "npm 依赖").unwrap();
    fs::write(node.join("../package-lock.json"), "{}").unwrap();
    assert!(workspace::selected(&state, npm, &|| true).is_err());
    fs::write(node.join("../package-lock.json"), lock).unwrap();
    for row in rows {
        workspace::selected(&state, row, &|| true).unwrap();
    }
    assert!(!object.exists() && !bytecode.exists() && !node.join("demo/package.json").exists());
    assert!(go.join("aa/keep").exists() && py.join("orphan.cpython-312.pyc").exists());
    assert!(
        node.join("../package-lock.json").exists() && browser.join("Default/Bookmarks").exists()
    );
}

#[test]
fn workspace_cache_budget_trial_permission_pause_revoke_and_failures() {
    use patrol::review::{
        panel,
        workspace::{self, budget::*},
    };
    let (_tmp, p, _, state) = fixture();
    let roots = [p.repo.clone()];
    let (session, build) = rust_sample(&p.repo);
    let scan = || workspace::scan(&state, &roots, false, || true).unwrap();
    let preview = || summary(&state, &panel(&state).unwrap()).unwrap().remove(0);
    scan();
    let v = preview();
    let id = v["id"].as_str().unwrap();
    let trial = &v["trial"];
    assert_eq!(trial[0], trial[2]);
    assert!(trial[1].as_u64().unwrap() > 0);
    let limits = |automatic| {
        Some(Limits {
            hours: 72,
            cap: 1,
            reserve: 0,
            automatic,
        })
    };
    assert!(configure(&state, id, limits(true), |_| false).is_err());
    configure(&state, id, limits(false), |_| panic!()).unwrap();
    assert!(preview()["alert"] == true);
    assert_eq!(patrol(&state, &roots, &|| true).unwrap().len(), 1);
    configure(&state, id, limits(true), |_| true).unwrap();
    scan();
    assert!(patrol(&state, &roots, &|| false).unwrap().is_empty());
    configure(&state, id, None, |_| panic!()).unwrap();
    assert!(patrol(&state, &roots, &|| true).unwrap().is_empty());
    let f = session.join("query-cache.bin");
    assert!(f.exists());
    configure(&state, id, limits(true), |_| true).unwrap();
    fs::write(build.join("out/unknown"), "keep").unwrap();
    let lines = patrol(&state, &roots, &|| true).unwrap();
    assert!(
        !f.exists() && build.join("out/unknown").exists(),
        "{lines:?}"
    );
    let log = patrol::activity(&state).unwrap();
    assert!(log.iter().any(|r| r["skipped"] == true));
    assert!(log.iter().any(|r| r["freed"].is_i64()));
}

#[test]
fn workspace_project_index_links_roots_and_keeps_last_snapshot() {
    use patrol::review::workspace::{self, projects};
    let (tmp, p, tree, state) = fixture();
    git(&p.repo, &["worktree", "lock", "../work tree"]);
    git(&p.repo, &["worktree", "add", "--detach", "../gone"]);
    fs::rename(tmp.path().join("gone"), tmp.path().join("renamed")).unwrap();
    fs::create_dir_all(p.repo.join(".claude/worktrees/helper")).unwrap();
    let roots = [tmp.path().to_owned(), p.repo.clone(), tree.clone()];
    workspace::scan(&state, &roots, false, || true).unwrap();
    let list = projects::list(&state).unwrap();
    let project = list.iter().find(|v| v["common"].is_string()).unwrap();
    let members = project["trees"].as_array().unwrap();
    assert_eq!(
        members.iter().filter(|v| v["source"] == "主仓库").count(),
        1,
        "{project}"
    );
    assert!(members.iter().any(|v| v["state"] == "已锁定"), "{project}");
    assert!(members.iter().any(|v| v["state"] == "失效登记"));
    assert!(members.iter().any(|v| v["state"] == "未登记辅助目录"));
    assert!(workspace::scan(&state, &roots, false, || false).is_err());
    assert_eq!(list, projects::list(&state).unwrap());
    assert!(projects::sample(&state, project["id"].as_str().unwrap(), &[], || true).is_err());
    assert!(tree.join("asset.blend").exists());
    workspace::scan(&state, &roots, false, || true).unwrap();
    assert_eq!(projects::list(&state).unwrap().len(), list.len());
}
#[test]
fn workspace_project_retention_is_separate_and_revocable() {
    use patrol::review::workspace::{
        self,
        projects::{self, policy::*},
    };
    let (_tmp, p, _, state) = fixture();
    let roots = [p.repo.clone()];
    let (session, _) = rust_sample(&p.repo);
    let sample = || workspace::scan(&state, &roots, false, || true).unwrap();
    sample();
    let project = projects::list(&state).unwrap().remove(0);
    let id = project["id"].as_str().unwrap();
    let settings = |automatic| {
        Some(Settings {
            capacity: 1,
            hours: 24,
            types: vec!["Rust 构建缓存".into()],
            automatic,
            ..Default::default()
        })
    };
    assert!(configure(&state, id, settings(true), |_| false).is_err());
    configure(&state, id, settings(false), |_| panic!()).unwrap();
    let run = || patrol(&state, &roots, &|| true, &[]).unwrap();
    assert_eq!(run().len(), 1);
    assert!(run().is_empty());
    configure(&state, id, settings(true), |_| true).unwrap();
    assert!(patrol(&state, &roots, &|| false, &[]).unwrap().is_empty());
    sample();
    assert!(run().iter().all(|s| !s.contains("已移除")));
    configure(&state, id, None, |_| panic!()).unwrap();
    assert!(run().is_empty());
    assert!(session.join("query-cache.bin").exists());
}

#[test]
fn workspace_project_sample_process() {
    if std::env::var_os("DECK_SAMPLE_FIXTURE").is_none() {
        return;
    }
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    println!("PORT={}", server.local_addr().unwrap().port());
    let mut line = String::new();
    std::io::stdin().read_line(&mut line).unwrap();
}
#[test]
fn workspace_project_sample_reports_process_without_control() {
    use patrol::review::workspace::{self, projects};
    use std::{
        io::{BufRead, BufReader, Write},
        os::windows::process::CommandExt,
        process::Stdio,
    };
    let (tmp, p, _, state) = fixture();
    let roots = [tmp.path().to_owned()];
    let binary = p.repo.join("local-fixture.exe");
    fs::copy(std::env::current_exe().unwrap(), &binary).unwrap();
    workspace::scan(&state, &roots, false, || true).unwrap();
    let group = projects::list(&state).unwrap().remove(0);
    let id = group["id"].as_str().unwrap();
    let mut child = Command::new(binary)
        .creation_flags(0x08000000)
        .env("DECK_SAMPLE_FIXTURE", "1")
        .args(["--exact", "workspace_project_sample_process", "--nocapture"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let reader = BufReader::new(child.stdout.take().unwrap());
    let mut lines = reader.lines();
    let port = lines
        .by_ref()
        .map(Result::unwrap)
        .find_map(|s| {
            s.split_once("PORT=")
                .map(|(_, n)| n.parse::<u16>().unwrap())
        })
        .unwrap();
    let snapshot = projects::sample(&state, id, &roots, || true).unwrap();
    assert!(child.try_wait().unwrap().is_none());
    writeln!(child.stdin.take().unwrap(), "exit").unwrap();
    assert!(child.wait().unwrap().success());
    let row = snapshot["processes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["pid"] == child.id())
        .unwrap();
    assert!(row["memory"].is_number() && row["cpu"].is_number());
    assert!(
        row["ports"]
            .as_array()
            .unwrap()
            .contains(&serde_json::json!(port))
    );
    assert_eq!(row["shared"], false);
    assert_eq!(snapshot["project"], group["id"]);
    assert!(patrol::activity(&state).unwrap().is_empty());
}

#[test]
fn workspace_volume_review_and_explicit_cache_selection() {
    use patrol::review::*;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::System::{IO::DeviceIoControl, Ioctl::FSCTL_SET_SPARSE};
    let (_tmp, p, _, state) = fixture();
    let repo = &p.repo;
    let write = |rel: &str| {
        let path = repo.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, [7u8; 8192]).unwrap();
        path
    };
    let web = repo.join("ui/.next/cache/webpack");
    let packed = write("ui/.next/cache/webpack/client/index.pack");
    write("ui/package.json");
    write("ui/package-lock.json");
    write("game/ProjectSettings/ProjectVersion.txt");
    write("game/Packages/packages-lock.json");
    write("game/Library/ShaderCache/0123456789abcdef.bin");
    write(".triton/cache/0123456789abcdef0123456789abcdef/__grp__kernel.json");
    write(".triton/cache/0123456789abcdef0123456789abcdef/kernel.ptx");
    for path in [
        "game/Library/ShaderCache",
        ".triton/cache",
        "ui/.next/cache/webpack",
    ] {
        old_workspace(&repo.join(path))
    }
    for path in [
        "src-tauri/target/release/bundle/setup.msi",
        "win-unpacked/resources/app.asar",
        "test-results/result.png",
        "docker_data.vhdx",
        "models/a.gguf",
        "cache.zip",
        ".pytest_cache/CACHEDIR.TAG",
        ".pytest_cache/config.pem",
        ".pytest_cache/fix.patch",
        ".pytest_cache/data.sqlite",
    ] {
        write(path);
    }
    old_workspace(&repo.join(".pytest_cache"));
    let sparse = repo.join("disk.vhdx");
    let f = File::create(&sparse).unwrap();
    let mut returned = 0;
    assert_ne!(
        unsafe {
            DeviceIoControl(
                f.as_raw_handle(),
                FSCTL_SET_SPARSE,
                std::ptr::null(),
                0,
                std::ptr::null_mut(),
                0,
                &mut returned,
                std::ptr::null_mut(),
            )
        },
        0
    );
    f.set_len(1 << 30).unwrap();
    drop(f);
    fs::hard_link(repo.join("cache.zip"), repo.join("copy.zip")).unwrap();
    let roots = [repo.clone(), repo.join("ui"), repo.clone()];
    let scan = |execute| workspace::scan(&state, &roots, execute, || true).unwrap();
    scan(true);
    assert!(packed.exists());
    let v = panel(&state).unwrap();
    let volume = &v["storage"]["volumes"][0];
    let kinds = &volume["categories"];
    assert_eq!(kinds["已有归档"]["files"], 2);
    assert_eq!(kinds["已有归档"]["logical"], 16384);
    assert_eq!(kinds["已有归档"]["allocated"], 8192);
    assert_eq!(volume["shared"], 8192);
    assert_eq!(kinds["虚拟磁盘 · 单独审查"]["logical"], 1 << 30);
    assert!(kinds["虚拟磁盘 · 单独审查"]["allocated"].as_u64().unwrap() < 1 << 30);
    for kind in [
        "Webpack 构建缓存",
        "Unity 着色器缓存",
        "Triton 编译缓存",
        "Tauri 安装包与发布产物",
        "Electron 安装包与发布产物",
        "测试证据与镜像",
        "容器存储 · 单独审查",
        "模型与运行时文件",
        "补丁",
        "数据库",
        "密钥与凭据",
    ] {
        assert!(kinds[kind]["files"].is_number(), "{kind} {v}");
    }
    assert_eq!(volume["estimate"], 4 * 8192, "{v}");
    assert!(workspace::scan(&state, &roots, false, || false).is_err());
    assert_eq!(panel(&state).unwrap()["storage"], v["storage"]);
    let row = v["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["kind"] == "Webpack 构建缓存")
        .unwrap();
    write("ui/.next/cache/webpack/local.patch");
    assert!(workspace::selected(&state, row, &|| true).is_err());
    assert!(packed.exists());
    fs::remove_file(web.join("local.patch")).unwrap();
    old_workspace(&web);
    scan(false);
    let list = panel(&state).unwrap();
    let row = list["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["kind"] == "Webpack 构建缓存")
        .unwrap();
    workspace::selected(&state, row, &|| true).unwrap();
    assert!(!web.exists() && sparse.exists() && repo.join(".pytest_cache/config.pem").exists());
    assert!(repo.join("game/Library/ShaderCache").exists());
}

#[test]
fn separate_checkout_requires_explicit_selection_and_preserves_branch() {
    use patrol::review::*;
    let (tmp, p, tree, state) = fixture();
    let second = tmp.path().join("external");
    fs::create_dir(&second).unwrap();
    git(
        &p.repo,
        &["worktree", "move", "../work tree", "../external/tree"],
    );
    assert!(!tree.exists());
    let path = second.join("tree");
    let file = path.join("asset.blend");
    let roots = [p.repo.clone(), second.canonicalize().unwrap()];
    let scan = || {
        age(&path);
        age(&p.repo.join(".git/worktrees"));
        patrol::run_scoped(&state, &p, &p.repo, true, None, &roots, true, || true).unwrap();
        panel(&state).unwrap()["items"][0].clone()
    };
    let unmerged = scan();
    assert!(unmerged["eligible"] != true && file.exists());
    git(&p.repo, &["merge", "--ff-only", "models"]);
    let first = scan();
    assert_eq!(first["eligible"], true, "{first}");
    assert!(path.exists());
    let execute = |v: &serde_json::Value| {
        patrol::cleanup_task(true, || {
            patrol::selected_external(&state, &p, &p.repo, &second, v, || true)
        })
    };
    fs::write(&file, "different").unwrap();
    assert!(execute(&first).is_err());
    assert_ne!(scan()["eligible"], true);
    git(&path, &["add", "asset.blend"]);
    assert_ne!(scan()["eligible"], true);
    git(&path, &["restore", "--staged", "--worktree", "asset.blend"]);
    fs::write(path.join("only.txt"), "unique").unwrap();
    assert_ne!(scan()["eligible"], true);
    fs::remove_file(path.join("only.txt")).unwrap();
    fs::write(p.repo.join(".git/info/exclude"), "*.pem\n").unwrap();
    fs::write(path.join("private.pem"), "fixture").unwrap();
    assert_ne!(scan()["eligible"], true);
    assert!(path.join("private.pem").exists());
    fs::remove_file(path.join("private.pem")).unwrap();
    let row = scan();
    assert_eq!(row["eligible"], true, "{row}");
    assert!(patrol::selected_external(&state, &p, &p.repo, &path, &row, || true).is_err());
    assert!(patrol::selected_external(&state, &p, &p.repo, &second, &row, || false).is_err());
    assert!(file.exists() && patrol::history(&state).unwrap().is_empty());
    execute(&row).unwrap();
    assert!(!path.exists());
    assert_eq!(
        git(&p.repo, &["rev-parse", "models"]),
        git(&p.repo, &["rev-parse", "main"])
    );
    let history = patrol::history(&state).unwrap();
    let audit = &history[0];
    assert_eq!(audit["pathAfter"], false);
    assert_eq!(audit["registeredAfter"], false);
    assert_eq!(audit["branchDeleted"], false);
    assert_eq!(
        audit["freed"],
        audit["freeAfter"].as_i64().unwrap() - audit["freeBefore"].as_i64().unwrap()
    );
    assert!(execute(&row).is_err());
    assert_eq!(patrol::history(&state).unwrap().len(), 1);
}

#[test]
fn partial_manual_batch_records_failure_instead_of_skip() {
    use patrol::review::*;
    let (_tmp, p, _, state) = fixture();
    let dir = p.repo.join(".pytest_cache");
    fs::create_dir(&dir).unwrap();
    for f in ["CACHEDIR.TAG", "data"] {
        fs::write(dir.join(f), "synthetic").unwrap()
    }
    old_workspace(&dir);
    workspace::scan(&state, std::slice::from_ref(&p.repo), false, || true).unwrap();
    let row = &panel(&state).unwrap()["items"][0];
    patrol::cleanup_task(true, || {
        let error = workspace::selected(&state, row, &|| fs::read_dir(&dir).unwrap().count() == 2)
            .unwrap_err();
        assert!(
            patrol::selection_error(&state, row["path"].as_str().unwrap(), &error.to_string())
                .unwrap()
        );
        assert!(!patrol::selection_error(&state, "unselected", "未通过核验").unwrap());
    });
    let log = patrol::activity(&state).unwrap();
    assert_eq!(log.len(), 2);
    assert_eq!(log[0]["skipped"], true);
    assert_eq!(log[1]["failed"], true);
    assert_eq!(log[1]["pending"], true);
    assert!(
        log[1]["reconciliation"]
            .as_str()
            .unwrap()
            .contains("部分清理")
    );
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
}
