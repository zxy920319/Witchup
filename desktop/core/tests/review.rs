//! Only generated repositories. No Git invocation on untrusted local repositories.
use std::{
    fs::{self, File},
    os::windows::fs::OpenOptionsExt,
    path::Path,
    process::Command,
};
use witchup_core::{
    Result,
    review::{GitFacts, Selection},
};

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
    String::from_utf8(out.stdout).unwrap().trim_end().to_owned()
}

fn facts(repo: &Path, p: &Path) -> GitFacts {
    let root = p.canonicalize().unwrap();
    let listed = git(repo, &["worktree", "list", "--porcelain", "-z"]);
    let row = listed.split("\0\0").skip(1).find(|r| {
        r.split('\0')
            .next()
            .unwrap()
            .strip_prefix("worktree ")
            .is_some_and(|s| Path::new(s).canonicalize().ok() == Some(root.clone()))
    });
    let meta = git(p, &["rev-parse", "--absolute-git-dir"]);
    GitFacts {
        root,
        main: repo.canonicalize().unwrap(),
        registered: row.is_some(),
        locked: row.is_none_or(|r| r.contains("\0locked") || r.contains("\0prunable"))
            || Path::new(&meta).join("index.lock").exists(),
        branch: git(p, &["branch", "--show-current"]),
        target: "main".into(),
        head: git(p, &["rev-parse", "HEAD"]),
        target_head: git(repo, &["rev-parse", "refs/heads/main"]),
        merged: git(p, &["rev-list", "refs/heads/main..HEAD"]).is_empty(),
        clean_including_ignored: git(p, &["status", "--porcelain=v1", "-z", "--ignored", "-uall"])
            .is_empty(),
        gitlinks_or_hidden: git(p, &["ls-files", "--stage"])
            .lines()
            .any(|l| l.starts_with("160000 "))
            || git(p, &["ls-files", "-v"])
                .lines()
                .any(|l| !l.starts_with("H ")),
        idle: Some(true), // only the test owns these repositories
    }
}
#[test]
fn post_completion_only() -> Result<()> {
    let d = tempfile::tempdir()?;
    let base = d.path();
    git(base, &["init", "-b", "main", "main"]);
    let repo = base.join("main");
    fs::write(repo.join(".gitignore"), ".env\n")?;
    fs::write(repo.join("payload"), "only test data")?;
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-m", "fixture"]);
    assert!(Selection::finished(&repo, false).is_err());
    assert!(
        Selection::finished(&repo, true)?
            .preview(facts(&repo, &repo))
            .is_err()
    );
    for case in [
        "merged",
        "unmerged",
        "detached",
        "ignored",
        "late",
        "head",
        "lock",
        "busy",
        "submodule",
        "nested",
        "identity",
        "unknown",
        "changed",
        "dirty",
        "hidden",
        "index",
        "private",
    ] {
        let p = base.join(case);
        let path = p.to_str().unwrap();
        if case == "detached" {
            git(&repo, &["worktree", "add", "--detach", path, "main"]);
        } else {
            git(&repo, &["worktree", "add", "-b", case, path, "main"]);
        }
        let scope = Selection::finished(&p, true)?;
        let prior = facts(&repo, &p);
        if case == "detached" {
            assert!(scope.preview(prior).is_err());
            continue;
        }
        let preview = scope.preview(prior.clone())?;
        let payload = p.join("payload");
        let mut lock = None;
        match case {
            "unmerged" | "head" => {
                git(&p, &["commit", "--allow-empty", "-m", "local"]);
            }
            "ignored" => fs::write(p.join(".env"), "synthetic")?,
            "late" => fs::write(p.join("new"), "late")?,
            "lock" => {
                git(&repo, &["worktree", "lock", path]);
            }
            "busy" => lock = Some(File::options().read(true).share_mode(0).open(&payload)?),
            "nested" => {
                git(&p, &["init", "child"]);
            }
            "submodule" => {
                git(
                    &p,
                    &[
                        "update-index",
                        "--add",
                        "--cacheinfo",
                        "160000",
                        &prior.head,
                        "module",
                    ],
                );
                git(&p, &["commit", "-m", "gitlink"]);
            }
            "identity" => {
                fs::rename(&payload, p.join("before"))?;
                fs::copy(p.join("before"), &payload)?;
                fs::remove_file(p.join("before"))?;
            }
            "changed" | "dirty" => fs::write(&payload, "changed")?,
            "hidden" => {
                git(&p, &["update-index", "--assume-unchanged", "payload"]);
            }
            "index" => fs::write(
                Path::new(&git(&p, &["rev-parse", "--absolute-git-dir"])).join("index.lock"),
                "",
            )?,
            "private" => fs::write(p.join("private.db"), "untouched")?,
            _ => (),
        }
        // Even stale "clean" Git evidence must not hide these changes.
        let mut now = if matches!(
            case,
            "busy" | "changed" | "private" | "late" | "identity" | "ignored"
        ) {
            prior
        } else {
            facts(&repo, &p)
        };
        if case == "unknown" {
            now.idle = None
        }
        assert_eq!(scope.unchanged(&preview, now), case == "merged", "{case}");
        drop(lock);
        assert!(p.join(".git").exists() && payload.exists());
        if case == "ignored" {
            assert_eq!(fs::read(p.join(".env"))?, b"synthetic")
        }
        if case == "late" {
            assert!(p.join("new").exists())
        }
    }
    Ok(())
}
#[test]
fn metadata_only_after_completion() -> Result<()> {
    use std::time::{Duration, SystemTime};
    let temp = tempfile::tempdir()?;
    let state = tempfile::tempdir()?;
    let root = temp.path();
    fs::write(root.join(".git"), b"untrusted reference never followed")?;
    fs::write(root.join(".env"), b"excluded")?;
    fs::write(root.join("app.py"), b"s")?;
    fs::write(root.join("package.json"), b"{}")?;
    fs::write(root.join("pnpm-lock.yaml"), b"")?;
    let cache = root.join("__pycache__");
    fs::create_dir(&cache)?;
    for (name, days) in [("app.a.pyc", 6), ("app.b.pyc", 7), ("absent.c.pyc", 8)] {
        let path = cache.join(name);
        fs::write(&path, b"cache")?;
        File::options()
            .write(true)
            .open(path)?
            .set_modified(SystemTime::now() - Duration::from_secs(days * 86400 + 30))?;
    }
    let modules = root.join("node_modules");
    fs::create_dir(&modules)?;
    fs::write(modules.join("file"), b"data")?;
    let scope = Selection::finished(root, true)?;
    let dir = state.path();
    let result = scope.estimate(dir, || true)?;
    assert_eq!((result.modules_bytes, result.venv_bytes), (4, 0));
    assert_eq!(
        (
            result.kind,
            result.total,
            result.dependencies,
            result.candidates,
            result.bytecode,
            result.skipped
        ),
        ("linked", 22, 19, 1, 5, 1)
    );
    assert_eq!(
        result.samples,
        vec![(r"__pycache__\app.b.pyc".to_owned(), 5)]
    );
    assert!(result.pnpm && !result.uv);
    fs::write(cache.join(".git"), b"nested")?;
    assert_eq!(scope.estimate(dir, || true)?.candidates, 0);
    // A selected checkout named __pycache__ cannot use source files above it.
    let nested = Selection::finished(&cache, true)?;
    assert_eq!(nested.estimate(dir, || true)?.candidates, 0);
    fs::remove_file(cache.join(".git"))?;
    assert!(scope.estimate(dir, || false).is_err());
    witchup_core::cleanup::add(dir, &modules, "protect")?;
    assert_eq!(scope.estimate(dir, || true)?.dependencies, 15);
    assert_eq!(fs::read(modules.join("file"))?, b"data");
    Ok(())
}
#[test]
fn reversible_dependencies() -> Result<()> {
    let path = std::env::current_exe()?
        .ancestors()
        .find(|p| p.ends_with("debug") || p.ends_with("release"))
        .unwrap()
        .join("WuMode-File-Worker.exe");
    use sha2::{Digest, Sha256};
    let image = witchup_core::Image {
        digest: Sha256::digest(fs::read(&path)?).into(),
        path,
    };
    let d = tempfile::tempdir()?;
    let state = tempfile::tempdir()?;
    let dir = state.path();
    let repo = d.path().join("main");
    git(d.path(), &["init", "-b", "main", "main"]);
    fs::write(repo.join(".gitignore"), ".env\nnode_modules/\n.venv/\n")?;
    fs::write(repo.join("doc"), "fixture")?;
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-m", "fixture"]);
    let tree = d.path().join("linked");
    git(
        &repo,
        &[
            "worktree",
            "add",
            "-b",
            "work",
            tree.to_str().unwrap(),
            "main",
        ],
    );
    let main = Selection::finished(&repo, true)?;
    for (root, tool, folder, a, b) in [
        (&repo, "uv", ".venv", "pyproject.toml", "uv.lock"),
        (
            &tree,
            "pnpm",
            "node_modules",
            "package.json",
            "pnpm-lock.yaml",
        ),
    ] {
        let scope = Selection::finished(root, true)?;
        let dep = root.join(folder);
        let held = root.join(format!(".witchup-held-{tool}")).join("payload");
        let plan = |restore| scope.dependencies(&main, dir, &image, tool, restore, &|| true);
        fs::write(root.join(a), "manifest")?;
        fs::write(root.join(b), "lock")?;
        fs::create_dir(&dep)?;
        fs::write(dep.join("lib"), "original")?;
        git(root, &["add", "-f", &format!("{folder}/lib")]);
        assert!(plan(false).is_err());
        git(root, &["restore", "--staged", "--", folder]);
        let cache = tempfile::tempdir()?;
        let alias = cache.path().join("entry");
        fs::hard_link(dep.join("lib"), &alias)?;
        assert!(plan(false).is_err());
        let approved = Selection::finished(root, true)?.with_dependency_store(cache.path())?;
        let shared = |restore| approved.dependencies(&main, dir, &image, tool, restore, &|| true);
        assert_eq!(shared(false)?.shared(), 1);
        let third = d.path().join("extra");
        fs::hard_link(&alias, &third)?;
        assert!(shared(false).is_err());
        fs::remove_file(third)?;
        shared(false)?.apply(&|| true)?;
        assert_eq!(fs::read(&alias)?, b"original");
        assert!(plan(true).is_err());
        shared(true)?.apply(&|| true)?;
        assert_eq!(fs::read(&alias)?, b"original");
        fs::remove_file(alias)?;
        let reader = File::open(dep.join("lib"))?;
        assert_eq!(scope.estimate(dir, || true)?.busy, 1);
        assert!(plan(false).is_err());
        drop(reader);
        let first = plan(false)?;
        assert_eq!(first.totals(), (1, 8));
        if root == &tree {
            assert_eq!(first.preview_delivery(&|| true)?, Some(true));
            assert!(!held.exists());
            assert_eq!(fs::read(dep.join("lib"))?, b"original");
            assert!(first.preview_delivery(&|| false).is_err());
            let _busy = File::open(dep.join("lib"))?;
            assert!(first.preview_delivery(&|| true).is_err());
        } else {
            assert!(first.preview_delivery(&|| true).is_err());
        }
        fs::write(root.join("late"), "after preview")?;
        assert!(first.preview_delivery(&|| true).is_err());
        assert!(first.apply(&|| true).is_err());
        assert!(dep.exists() && !held.exists());
        fs::write(root.join(".env"), "synthetic")?;
        assert!(plan(false).is_err());
        fs::remove_file(root.join(".env"))?;
        if root == &tree {
            git(&repo, &["worktree", "lock", root.to_str().unwrap()]);
            assert!(plan(false).is_err());
            git(&repo, &["worktree", "unlock", root.to_str().unwrap()]);
        }
        let prior = plan(false)?;
        git(root, &["commit", "--allow-empty", "-m", "advance"]);
        assert!(prior.preview_delivery(&|| true).is_err());
        assert!(prior.apply(&|| true).is_err());
        if root == &tree {
            assert_eq!(plan(false)?.preview_delivery(&|| true)?, Some(false));
            assert_eq!(fs::read(dep.join("lib"))?, b"original");
        }
        assert!(dep.exists() && !held.exists());
        let p = plan(false)?;
        assert!(p.apply(&|| false).is_err());
        let late = root.join("late-at-rename");
        let p = plan(false)?;
        let result = p.apply(&|| {
            if fs::read_dir(&dep).is_err_and(|e| e.raw_os_error() == Some(32)) && !late.exists() {
                fs::write(&late, b"preserve").unwrap();
            }
            true
        });
        assert!(result.is_err() && dep.exists() && !held.exists());
        assert_eq!(fs::read(&late)?, b"preserve");
        plan(false)?.apply(&|| true)?;
        assert!(!dep.exists());
        assert_eq!(fs::read(held.join("lib"))?, b"original");
        assert!(!git(root, &["status", "--porcelain", "-uall"]).contains(".witchup-held"));
        fs::create_dir(&dep)?;
        assert!(plan(true).is_err());
        fs::remove_dir(&dep)?;
        let again = Selection::finished(root, true)?;
        again
            .dependencies(&main, dir, &image, tool, true, &|| true)?
            .apply(&|| true)?;
        assert_eq!(fs::read(dep.join("lib"))?, b"original");
        assert!(!held.exists());
        plan(false)?.apply(&|| true)?;
        let modified = fs::metadata(held.join("lib"))?.modified()?;
        fs::write(held.join("lib"), "modified")?;
        File::options()
            .write(true)
            .open(held.join("lib"))?
            .set_modified(modified)?;
        assert!(plan(true).is_err());
        assert!(!dep.exists());
        assert_eq!(fs::read(held.join("lib"))?, b"modified");
    }
    Ok(())
}
#[test]
#[ignore = "explicit offline tools and isolated generated packages only"]
fn offline_dependencies() -> Result<()> {
    use sha2::{Digest, Sha256};
    let path = std::env::current_exe()?
        .ancestors()
        .find(|p| p.ends_with("debug") || p.ends_with("release"))
        .unwrap()
        .join("WuMode-File-Worker.exe");
    let image = witchup_core::Image {
        digest: Sha256::digest(fs::read(&path)?).into(),
        path,
    };
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../validation/offline_deps.py");
    for (tool, mode) in [
        ("uv", "copy"),
        ("pnpm", "copy"),
        ("uv", "hardlink"),
        ("pnpm", "hardlink"),
    ] {
        let d = tempfile::Builder::new().prefix("probe057-").tempdir()?;
        let root = d.path();
        let state = tempfile::tempdir()?;
        git(root, &["init", "-b", "main"]);
        fs::write(root.join(".gitignore"), "node_modules/\n.venv/\n")?;
        git(root, &["add", ".gitignore"]);
        git(root, &["commit", "-m", "fixture"]);
        let exe = std::env::var_os(format!("TEST_{}", tool.to_ascii_uppercase()))
            .ok_or("missing tool")?;
        assert!(
            Command::new("python")
                .args(["-I"])
                .arg(&script)
                .arg(tool)
                .arg(&exe)
                .arg(state.path())
                .arg(mode)
                .current_dir(root)
                .status()?
                .success()
        );
        let ledger = tempfile::tempdir()?;
        let mut scope = Selection::finished(root, true)?;
        if mode == "hardlink" {
            scope = scope.with_dependency_store(&state.path().join(if tool == "uv" {
                "cache"
            } else {
                "store"
            }))?;
        }
        for restore in [false, true] {
            let plan =
                scope.dependencies(&scope, ledger.path(), &image, tool, restore, &|| true)?;
            println!(
                "tool={tool} mode={mode} restore={restore} shared={} totals={:?}",
                plan.shared(),
                plan.totals()
            );
            if mode == "hardlink" {
                assert!(plan.shared() > 0);
            }
            plan.apply(&|| true)?;
        }
        let mut cmd = if tool == "uv" {
            let mut c = Command::new(root.join(".venv/Scripts/python.exe"));
            c.args([
                "-I",
                "-B",
                "-c",
                "import demo_pkg; assert demo_pkg.answer==42",
            ]);
            c
        } else {
            let mut c = Command::new("node");
            c.args([
                "-e",
                "if(require('./node_modules/demo-pkg')!==42)process.exit(1)",
            ]);
            c
        };
        assert!(
            cmd.current_dir(root)
                .env_clear()
                .env("SystemRoot", std::env::var_os("SystemRoot").unwrap())
                .status()?
                .success()
        );
    }
    Ok(())
}
#[test]
fn local_commit_containment() -> Result<()> {
    let base = tempfile::tempdir()?;
    let state = tempfile::tempdir()?;
    let repo = base.path().join("repo");
    let linked = base.path().join("linked");
    git(base.path(), &["init", "-b", "main", "repo"]);
    git(&repo, &["commit", "--allow-empty", "-m", "base"]);
    git(
        &repo,
        &["worktree", "add", "-b", "feature", linked.to_str().unwrap()],
    );
    let main = Selection::finished(&repo, true)?;
    let selection = Selection::finished(&linked, true)?;
    let check = || selection.local_delivery(&main, state.path(), || true);
    assert_eq!(check()?.included, Some(true));
    git(&linked, &["commit", "--allow-empty", "-m", "new"]);
    assert_eq!(check()?.included, Some(false));
    git(&repo, &["worktree", "lock", linked.to_str().unwrap()]);
    assert!(check().is_err());
    git(&repo, &["worktree", "unlock", linked.to_str().unwrap()]);
    git(&repo, &["merge", "--no-ff", "feature", "-m", "fixture"]);
    assert_eq!(check()?.included, Some(true));
    assert!(
        selection
            .local_delivery(&main, state.path(), || false)
            .is_err()
    );
    let tip = git(&repo, &["rev-parse", "HEAD"]);
    let path = repo.join(".git/objects").join(&tip[..2]).join(&tip[2..]);
    fs::rename(&path, path.with_extension("saved"))?;
    assert_eq!(check()?.included, None);
    fs::rename(path.with_extension("saved"), &path)?;
    git(&repo, &["pack-refs", "--all", "--prune"]);
    assert_eq!(check()?.included, Some(true));
    git(&repo, &["repack", "-ad"]);
    assert!(!path.exists());
    assert_eq!(check()?.included, Some(true));
    let idx = fs::read_dir(repo.join(".git/objects/pack"))?
        .flatten()
        .map(|e| e.path())
        .find(|p| p.extension().is_some_and(|s| s == "idx"))
        .unwrap();
    fs::rename(&idx, idx.with_extension("saved"))?;
    assert_eq!(check()?.included, None);
    fs::write(&idx, b"broken index")?;
    assert_eq!(check()?.included, None);
    fs::remove_file(&idx)?;
    fs::rename(idx.with_extension("saved"), &idx)?;
    assert_eq!(check()?.included, Some(true));
    git(&linked, &["commit", "--allow-empty", "-m", "another"]);
    assert_eq!(check()?.included, Some(false));
    git(&repo, &["merge", "--no-ff", "feature", "-m", "again"]);
    assert_eq!(check()?.included, Some(true));
    Ok(())
}
#[test]
fn compact_verified_hold_only() -> Result<()> {
    use sha2::{Digest, Sha256};
    let path = std::env::current_exe()?
        .ancestors()
        .find(|p| p.ends_with("debug") || p.ends_with("release"))
        .unwrap()
        .join("WuMode-File-Worker.exe");
    let image = witchup_core::Image {
        digest: Sha256::digest(fs::read(&path)?).into(),
        path,
    };
    let temp = tempfile::tempdir()?;
    let state = tempfile::tempdir()?;
    let root = temp.path();
    git(root, &["init", "-b", "main"]);
    fs::write(root.join(".gitignore"), ".venv/\n")?;
    fs::write(root.join("pyproject.toml"), "fixture")?;
    fs::write(root.join("uv.lock"), "fixture")?;
    git(root, &["add", "."]);
    git(root, &["commit", "-m", "fixture"]);
    let deps = root.join(".venv");
    fs::create_dir(&deps)?;
    let bytes = vec![42u8; 2 * 1024 * 1024];
    fs::write(deps.join("large.bin"), &bytes)?;
    let cache = tempfile::tempdir()?;
    let package = cache.path().join("shared.bin");
    fs::write(&package, vec![13u8; 3 * 1024 * 1024])?;
    fs::hard_link(&package, deps.join("shared.bin"))?;
    let scope = Selection::finished(root, true)?.with_dependency_store(cache.path())?;
    let plan = |restore| scope.dependencies(&scope, state.path(), &image, "uv", restore, &|| true);
    assert!(plan(false)?.compression_candidate(true).is_none());
    plan(false)?.apply(&|| true)?;
    assert!(plan(true)?.change_compression(true, &|| false).is_err());
    let before = plan(true)?;
    assert_eq!(
        before.compression_candidate(true).unwrap().0,
        Path::new(".venv/large.bin")
    );
    let held = root.join(".witchup-held-uv/payload/large.bin");
    let late = cache.path().join("late");
    fs::hard_link(&held, &late)?;
    assert!(before.change_compression(true, &|| true).is_err());
    fs::remove_file(late)?;
    let saved = plan(true)?.change_compression(true, &|| true)?;
    assert!(plan(true)?.compression_candidate(true).is_none());
    assert_eq!(fs::read(&package)?, vec![13u8; 3 * 1024 * 1024]);
    println!("allocated {} -> {}", saved.before, saved.after);
    assert!(saved.after < saved.before);
    let restored = plan(true)?.change_compression(false, &|| true)?;
    assert_eq!(
        (restored.before, restored.after),
        (saved.after, saved.before)
    );
    plan(true)?.apply(&|| true)?;
    assert_eq!(fs::read(deps.join("large.bin"))?, bytes);
    Ok(())
}

#[test]
fn split_top_level_dependency_estimates() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let state = tempfile::tempdir()?;
    let root = temp.path();
    fs::create_dir(root.join(".git"))?;
    for name in [
        "pyproject.toml",
        "uv.lock",
        "package.json",
        "pnpm-lock.yaml",
    ] {
        fs::write(root.join(name), b"fixture")?;
    }
    for (folder, bytes) in [
        (".venv/lib", 11),
        ("node_modules/pkg", 15),
        ("nested/node_modules", 3),
    ] {
        fs::create_dir_all(root.join(folder))?;
        fs::write(root.join(folder).join("entry"), vec![1; bytes])?;
    }
    let scope = Selection::finished(root, true)?;
    let result = scope.estimate(state.path(), || true)?;
    assert!(result.uv && result.pnpm);
    assert_eq!(
        (result.venv_bytes, result.modules_bytes, result.dependencies),
        (11, 15, 29)
    );
    Ok(())
}
#[test]
fn finished_preview_excludes_locked_session_indices_and_requires_source() -> Result<()> {
    use std::time::{Duration, SystemTime};
    let temp = tempfile::tempdir()?;
    let state = tempfile::tempdir()?;
    let root = temp.path();
    let cache = root.join("__pycache__");
    fs::create_dir(&cache)?;
    fs::create_dir(root.join(".git"))?;
    fs::create_dir(root.join("sessions"))?;
    let mut held = Vec::new();
    for index in [
        "sessions-index.json",
        "SESSION_INDEX.JSONL",
        r"sessions\thread.jsonl",
    ] {
        held.push(
            File::options()
                .write(true)
                .create_new(true)
                .share_mode(0)
                .open(root.join(index))?,
        );
    }
    fs::write(root.join("app.py"), b"src")?;
    let week = SystemTime::now() - Duration::from_secs(7 * 86400);
    for (name, stamp) in [
        ("app.a.pyc", week + Duration::from_secs(3600)),
        ("app.b.PYC", week),
        ("missing.c.pyc", week),
    ] {
        let f = File::create(cache.join(name))?;
        f.set_len(5)?;
        f.set_modified(stamp)?;
    }
    assert!(Selection::finished(root, false).is_err());
    let scope = Selection::finished(root, true)?;
    let result = scope.estimate(state.path(), || true)?;
    assert_eq!(
        (
            result.candidates,
            result.bytecode,
            result.skipped,
            result.busy
        ),
        (1, 5, 3, 0)
    );
    assert_eq!(result.samples, vec![(r"__pycache__\app.b.PYC".into(), 5)]);
    fs::rename(root.join("app.py"), root.join("other.py"))?;
    assert_eq!(scope.estimate(state.path(), || true)?.candidates, 0);
    assert_eq!(fs::read(root.join("other.py"))?, b"src");
    assert_eq!(fs::read(cache.join("app.b.PYC"))?, [0; 5]);
    drop(held);
    Ok(())
}
