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
    assert!(result.pnpm && !result.uv);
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
        .join("witchup-file-worker.exe");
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
        let reader = File::open(dep.join("lib"))?;
        assert_eq!(scope.estimate(dir, || true)?.busy, 1);
        assert!(plan(false).is_err());
        drop(reader);
        let first = plan(false)?;
        assert_eq!(first.totals(), (1, 8));
        fs::write(root.join("late"), "after preview")?;
        assert!(first.apply(&|| true).is_err());
        assert!(dep.exists() && !held.parent().unwrap().exists());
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
        assert!(prior.apply(&|| true).is_err());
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
        .join("witchup-file-worker.exe");
    let image = witchup_core::Image {
        digest: Sha256::digest(fs::read(&path)?).into(),
        path,
    };
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../validation/offline_deps.py");
    for tool in ["uv", "pnpm"] {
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
                .arg(exe)
                .arg(state.path())
                .current_dir(root)
                .status()?
                .success()
        );
        let scope = Selection::finished(root, true)?;
        for restore in [false, true] {
            let plan = scope.dependencies(&scope, state.path(), &image, tool, restore, &|| true)?;
            println!("tool={tool} restore={restore} totals={:?}", plan.totals());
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
