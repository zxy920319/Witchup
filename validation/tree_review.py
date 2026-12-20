"""Legacy checkout review on generated repositories. No network or personal Git settings."""
from pathlib import Path
import os
import sys
import tempfile
import time
from unittest.mock import patch

sys.path.insert(0, str(Path(sys.argv[1]).resolve()))
from witchup_vault import ops, projects


def denied(fn, reason):
    try:
        fn()
    except ValueError as exc:
        assert reason in str(exc)
    else:
        raise AssertionError("unexpected approval")


def isolated(command, **options):
    return original(command, env={"GIT_CONFIG_NOSYSTEM": "1", "GIT_CONFIG_GLOBAL": "NUL",
                                  "GIT_ALLOW_PROTOCOL": "file"}, **options)


original = projects.run
git = projects.git
with tempfile.TemporaryDirectory() as tmp, patch.object(projects, "run", isolated):
    base = Path(tmp)
    ops.ROOT = base/"state"
    repo, task, remote = base/"repo", base/"task", base/"offline.git"
    git(base, "init", "-b", "main", "repo")
    (repo/"src").mkdir()
    (repo/"src/test.txt").write_bytes(b"data")
    (repo/"src.md").write_bytes(b"docs")
    git(repo, "add", ".")
    git(repo, "-c", "user.name=Fixture", "-c", "user.email=test@example.invalid",
        "-c", "commit.gpgsign=false", "commit", "-m", "fixture")
    git(repo, "worktree", "add", "-b", "task", str(task))
    head = git(task, "rev-parse", "HEAD")
    denied(lambda: projects.local_tree(repo), "独立链接")
    assert projects.local_tree(task)["head"] == head
    with (task/"src/test.txt").open("rb") as handle:
        assert projects.busy(task, {handle.name:"fixture"}) == "fixture"
    git(repo, "worktree", "lock", str(task))
    denied(lambda: projects.local_tree(task), "锁定")
    git(repo, "worktree", "unlock", str(task))
    (task/"src.md").write_bytes(b"changed")
    denied(lambda: projects.local_tree(task), "未提交")
    (task/"src.md").write_bytes(b"docs")
    (repo/".git/info/exclude").write_text(".env\n")
    (task/".env").write_bytes(b"fixture")
    denied(lambda: projects.local_tree(task), "忽略文件")
    assert projects.local_tree(task, manual=True)["ignored"] == [".env"]
    (task/".env").unlink()
    detached = base/"detached"
    git(repo, "worktree", "add", "--detach", str(detached), "main")
    denied(lambda: projects.local_tree(detached), "游离")
    assert projects.local_tree(detached, manual=True)["detached"]
    assert git(task, "status", "--porcelain") == ""
    print("legacy main, clean, busy, lock, dirty, ignored and detached guarded")

    # The only remote is a local bare copy. No push, pull, fetch or external connection.
    git(base, "clone", "--bare", "--no-hardlinks", str(repo), str(remote))
    git(repo, "remote", "add", "fixture", str(remote))
    git(repo, "config", "branch.task.remote", "fixture")
    git(repo, "config", "branch.task.merge", "refs/heads/task")
    assert "默认分支已包含" in projects.report_tree(task)
    assert not ops.pref("armed", {})
    projects.enroll(task)
    assert len(ops.pref("armed", {})) == 1
    projects.forget(task)
    assert not ops.pref("armed", {})
    # T-V83. Legacy handler and real local bare origin with an audited Git allowlist.
    import ast
    from unittest.mock import Mock
    from witchup_vault import lifecycle
    git(repo, "remote", "add", "origin", str(remote))
    module = ast.parse((Path(sys.argv[1])/"witchup_vault/maintenance.py").read_bytes())
    handler, = [f for f in ast.walk(module) if isinstance(f, ast.FunctionDef) and f.name == "git_action"]
    box = Mock()
    scope = dict(pj=projects, lifecycle=lifecycle, messagebox=box)
    exec(compile(ast.Module([handler], []), "git_action", "exec"), scope)
    ui = Mock(statuses={})
    ui.selected.return_value = (None, None, None, task)
    ui.task.side_effect = lambda name, check, done, path: done(check())
    calls = []
    def fetch_evidence(path, *args):
        assert args[0] in ("rev-parse", "ls-remote", "merge-base")
        calls.append(args[0])
        return git(path, *args)
    with patch.object(projects, "git", fetch_evidence):
        box.askokcancel.return_value = False
        scope["git_action"](ui, "核验远端")
        assert not calls
        box.askokcancel.return_value = True
        scope["git_action"](ui, "核验远端")
        assert calls == ["rev-parse", "ls-remote", "merge-base"]
        assert ui.statuses[str(task)].startswith("已合并")
    assert git(task, "rev-parse", "HEAD") == head
    assert git(task, "status", "--porcelain") == ""
    print("legacy cancelled zero calls, confirmed one ls-remote, HEAD and status unchanged")
    remote.rename(base/"unreachable")
    result = projects.report_tree(task)
    assert result.startswith("保留") and "已包含" not in result
    assert git(task, "rev-parse", "HEAD") == head
    print("legacy local-only verification, explicit enroll/forget and missing remote retained")

    with patch.object(projects, "W", base), patch.object(projects, "busy", return_value="fixture"):
        stamp = time.time()
        for days in (29, 30, 31):
            old = stamp - days * ops.DAY
            refs = {projects.key(task): {"synthetic": (old,)}}
            with patch.object(projects.time, "time", return_value=stamp), \
                 patch.object(projects, "latest", return_value=old):
                denied(lambda: projects.recycle({"path":str(task)}, automatic=True, refs=refs),
                       "观察期" if days < 30 else "正在使用")
    assert not ops.pref("armed", {})
    assert git(task, "rev-parse", "HEAD") == head
    assert (task/"src/test.txt").read_bytes() == b"data"
    print("legacy simulated 29/30/31 days, busy veto, no session reads or removal")

    # No system Git config or personal projects. Fail after registration repair,
    # verify the original is usable, then relocate a second time.
    (base/"unreachable").rename(remote)
    # Recycle only this clean, freshly generated checkout, then recreate it.
    with patch.object(projects, "busy", return_value=False):
        approved = projects.inspect_tree(task)
        assert Path(approved["path"]).resolve() == base.resolve()/"task"
        assert Path(approved["main"]).resolve() == base.resolve()/"repo"
        assert approved["head"] == head
        assert git(task, "status", "--porcelain", "--ignored") == ""
        assert not task.is_junction() and not task.is_symlink()
        assert (task/"src.md").read_bytes() == b"docs"
        projects.recycle(approved)
        assert not task.exists() and git(repo, "rev-parse", "task") == head
        git(repo, "worktree", "add", str(task), "task")
        assert git(task, "rev-parse", "HEAD") == head
        assert (task/"src.md").read_bytes() == b"docs"
        assert (task/"src/test.txt").read_bytes() == b"data"
        print("legacy clean merged fixture recycled, re-added same branch and restored two files")
    # Stale preview must fail once the registered path is present again.
    marker = repo/".git/worktrees/detached/gitdir"
    assert marker.is_file() and Path(marker.read_text().strip()).samefile(detached/".git")
    import os
    stamp = time.time() - 31*ops.DAY
    for item in (marker, marker.with_name('index')):
        os.utime(item, (stamp, stamp))
    detached.rename(base/"relocated")
    stale = projects.prune(repo)
    assert "detached" in stale and "task" not in stale, stale
    (base/"relocated").rename(detached)
    denied(lambda: projects.prune(repo, stale), "重新预览")
    assert projects.prune(repo) == ""
    assert git(detached,"rev-parse","HEAD") == head
    assert git(task,"rev-parse","HEAD") == head
    print("legacy stale dry run, returned checkout invalidates prior approval")
    # Positive case: remove only the administration entry of a generated,
    # missing checkout. Retain the checkout bytes and its branch separately.
    disposable = base/"prune-fixture"
    git(repo, "worktree", "add", "-b", "prune-fixture", str(disposable), head)
    slot = repo/".git/worktrees/prune-fixture"
    assert Path((slot/"gitdir").read_text().strip()).samefile(disposable/".git")
    for item in (slot/"gitdir", slot/"index"):
        os.utime(item, (stamp, stamp))
    kept = base/"preserved"
    disposable.rename(kept)
    confirmed = projects.prune(repo)
    assert len(confirmed.splitlines()) == 1 and "prune-fixture" in confirmed, confirmed
    assert projects.prune(repo) == confirmed
    assert projects.prune(repo,confirmed) == "已清理失效管理记录。"
    assert projects.prune(repo) == "" and not slot.exists()
    assert (kept/"src/test.txt").read_bytes() == b"data"
    assert git(repo,"rev-parse","prune-fixture") == head
    for other in (task,detached):
        assert git(other,"rev-parse","HEAD") == head
        assert (other/"src/test.txt").read_bytes() == b"data"
    print("legacy approved stale entry removed, two live checkouts and original branch retained")
    with tempfile.TemporaryDirectory(dir=Path("target").resolve()) as dst, \
         patch.object(projects, "busy", return_value=False):
        target = Path(dst)/"copy"
        assert task.drive != target.drive
        def fail_check(cwd, *args, **kwargs):
            if Path(cwd) == target and args == ("rev-parse", "HEAD"):
                raise OSError("after registration")
            return git(cwd, *args, **kwargs)
        with patch.object(projects, "git", fail_check):
            try:
                projects.migrate_tree(task, target)
            except OSError as err:
                assert str(err) == "after registration"
            else:
                raise AssertionError("fault missed")
        assert git(task, "rev-parse", "HEAD") == head
        assert git(task, "status", "--porcelain") == ""
        assert Path(git(task, "rev-parse", "--show-toplevel")).samefile(task)
        assert (task/"src/test.txt").read_bytes() == b"data"
        final = Path(dst)/"verified"
        projects.migrate_tree(task, final)
        assert git(final, "rev-parse", "HEAD") == head
        assert Path(git(final, "rev-parse", "--show-toplevel")).samefile(final)
        assert (final/"src/test.txt").read_bytes() == b"data"
        backup, = base.glob("task.witchup-vault-backup-*")
        assert (backup/"src/test.txt").read_bytes() == b"data"
        print("legacy cross-volume repair failure restored path/HEAD, retry kept backup")
