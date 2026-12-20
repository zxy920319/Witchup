use super::*;
use std::time::SystemTime;

#[derive(PartialEq)]
struct Candidate {
    root: PathBuf,
    stamp: SystemTime,
    head: String,
    branch: String,
}

fn inspect(repo: &Path, slot: &Path) -> Result<Candidate> {
    let _slot = open(slot, true)?;
    for marker in [
        "locked",
        "index.lock",
        "HEAD.lock",
        "rebase-apply",
        "rebase-merge",
        "MERGE_HEAD",
        "CHERRY_PICK_HEAD",
        "bisect-start",
    ] {
        if slot.join(marker).try_exists()? {
            return Err("occupied".into());
        }
    }
    let read = |name: &str| -> Result<(String, SystemTime)> {
        let mut f = open(&slot.join(name), false)?;
        let meta = f.metadata()?;
        if meta.len() > 4096 || links(&f)? != 1 {
            return Err("invalid marker".into());
        }
        let mut s = String::new();
        f.read_to_string(&mut s)?;
        let value = s.trim_end_matches(['\r', '\n']);
        if value.contains(char::is_control) {
            return Err("unsafe path".into());
        }
        Ok((value.into(), meta.modified()?))
    };
    let (path, stamp) = read("gitdir")?;
    if stamp.elapsed()? <= Duration::from_secs(7 * 86400) || read("commondir")?.0 != "../.." {
        return Err("recent or unrelated".into());
    }
    let mut root = PathBuf::from(path);
    if root.file_name() != Some(".git".as_ref())
        || !root.pop()
        || !root.is_absolute()
        || root.components().next() != repo.components().next()
    {
        return Err("unavailable volume".into());
    }
    let _online = local_directory(root.parent().ok_or("no parent")?)?;
    if root.try_exists()? {
        return Err("present".into());
    }
    let branch = read("HEAD")?
        .0
        .strip_prefix("ref: refs/heads/")
        .ok_or("detached")?
        .to_owned();
    if !branch
        .bytes()
        .all(|c| c.is_ascii_alphanumeric() || b"-_./".contains(&c))
        || branch.contains("..")
    {
        return Err("unsupported branch".into());
    }
    let head = git(
        repo,
        &["rev-parse", "--verify", &format!("refs/heads/{branch}")],
    )?;
    Ok(Candidate {
        root,
        stamp,
        head,
        branch,
    })
}

pub fn review(
    state: &Path,
    repo: &Path,
    live: impl Fn() -> bool,
    confirm: impl Fn(&str) -> bool,
) -> Result<usize> {
    let base = repo.join(".git/worktrees");
    let _pins = local_directory(&repo.join(".git"))?;
    let _config = config(repo)?;
    if !base.try_exists()? {
        return Ok(0);
    }
    let _entries = local_directory(&base)?;
    let mut count = 0;
    for item in fs::read_dir(&base)? {
        if !live() {
            break;
        }
        let slot = item?.path();
        let Some(name) = slot.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if !name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
        {
            continue;
        }
        let Ok(row) = inspect(repo, &slot) else {
            continue;
        };
        let dry = || {
            git(
                repo,
                &[
                    "worktree",
                    "prune",
                    "--dry-run",
                    "--verbose",
                    "--expire=7.days.ago",
                ],
            )
        };
        let eligible = |out: &str| {
            out.lines()
                .any(|line| line.starts_with(&format!("Removing worktrees/{name}: ")))
        };
        let plan = dry()?;
        if !eligible(&plan) || !live() {
            continue;
        }
        let start = Instant::now();
        if !confirm(&format!(
            "仅移出这一条 Git 登记？\n{}\n分支 {}\n登记 {} 已超过七天，目录缺失。保留分支及登记备份。",
            row.root.display(),
            row.branch,
            name
        )) {
            continue;
        }
        if !live()
            || start.elapsed() > Duration::from_secs(120)
            || dry()? != plan
            || inspect(repo, &slot)? != row
        {
            return Err("changed".into());
        }
        let id: String =
            control(state)?.query_row("SELECT lower(hex(randomblob(16)))", [], |r| r.get(0))?;
        let backup = repo.join(".git").join(format!("witchup-held-{id}"));
        let log = intent(
            state,
            &id,
            "retire",
            serde_json::json!({"slot":slot,"backup":backup,"root":row.root,"head":row.head}),
        )?;
        let parent = local_directory(row.root.parent().ok_or("missing parent")?)?;
        if inspect(repo, &slot)? != row || !live() {
            return Err("changed".into());
        }
        let handle = File::options()
            .access_mode(DELETE | FILE_READ_ATTRIBUTES)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(&slot)?;
        if handle.metadata()?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
            || slot.join("locked").try_exists()?
            || row.root.try_exists()?
            || !live()
        {
            return Err("changed".into());
        }
        crate::cleanup::rename(&handle, &backup)?;
        drop(handle);
        drop(parent);
        if slot.try_exists()? || inspect(repo, &backup)? != row {
            return Err("check backup".into());
        }
        verified(log)?;
        count += 1;
    }
    Ok(count)
}

#[test]
fn stale_only_selected() -> Result<()> {
    let t = tempfile::tempdir()?;
    let repo = t.path().join("repo");
    let state = t.path().join("state");
    fs::create_dir(&repo)?;
    fs::create_dir(&state)?;
    git(&repo, &["init", "-b", "main"])?;
    git(
        &repo,
        &[
            "-c",
            "user.name=test",
            "-c",
            "user.email=test@example.invalid",
            "commit",
            "--allow-empty",
            "-m",
            "fixture",
        ],
    )?;
    let old = SystemTime::now() - Duration::from_secs(8 * 86400);
    for name in ["recent", "gone", "declined", "locked", "live", "returning"] {
        git(&repo, &["worktree", "add", "-b", name, name])?;
        let slot = repo.join(".git/worktrees").join(name);
        if name != "live" {
            fs::rename(repo.join(name), t.path().join(name))?;
        }
        if name != "recent" {
            File::options()
                .write(true)
                .open(slot.join("index"))?
                .set_modified(old)?;
            File::options()
                .write(true)
                .open(slot.join("gitdir"))?
                .set_modified(old)?;
        }
        if name == "locked" {
            fs::write(slot.join("locked"), "keep")?;
        }
    }
    let present = |name: &str| repo.join(".git/worktrees").join(name).exists();
    assert!(
        review(
            &state,
            &repo,
            || true,
            |m| {
                if m.contains("分支 returning\n") {
                    fs::rename(t.path().join("returning"), repo.join("returning")).unwrap();
                    true
                } else {
                    false
                }
            }
        )
        .is_err()
    );
    assert!(present("returning"));
    assert_eq!(
        review(&state, &repo, || true, |m| m.contains("分支 gone\n"))?,
        1
    );
    assert!(!present("gone"));
    for name in ["recent", "declined", "locked", "live", "returning"] {
        assert!(present(name));
    }
    assert_eq!(
        git(&repo, &["rev-parse", "gone"])?,
        git(&repo, &["rev-parse", "main"])?
    );
    Ok(())
}
