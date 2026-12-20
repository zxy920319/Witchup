"""Replay both pinned observers with disposable profiles, never load a Home provider."""
import json
import os
from pathlib import Path
import runpy
import subprocess
import sys
import tempfile

pin = runpy.run_path(str(Path(__file__).with_name("migration.py")))
git = pin["git"]
vault = Path(sys.argv[1]).resolve()
cases = [[], [[99990, 8]], [[99100, 50], [99000, 20], [98000, 10]],
         [[99099, 50], [99000, 20], [98000, 10]],
         [[99999, 30], [99120, 30], [99000, 20], [98000, 10]]]
requests = [json.dumps(dict(project="test", device="pi", sensors=[
    dict(id="sensor.pi_cpu", unit="%", cpu=True, rows=r)])) for r in cases]
result = subprocess.check_output(["target/debug/examples/home_parity.exe"],
                                 input="\n".join(requests), text=True, timeout=15)
desktop = [json.loads(v) for v in result.splitlines()]
assert len(desktop) == len(cases)
check = """
import home_observer as old, json, sys
assert old.settings is None
import targets, tempfile
from pathlib import Path
from unittest.mock import patch
with tempfile.TemporaryDirectory() as work:
    paths = [Path(work) / x / "same" for x in ("a", "b")]
    for path in paths:
        path.mkdir(parents=True)
    with patch.object(targets, "roots", return_value=paths):
        items=targets.projects()
        assert len(items)==2 and set(items.values())==set(paths)
        assert targets.projects()==items
        with patch.object(targets,"git",side_effect=AssertionError("unexpected git")):
            try:
                targets.project_read("test","unknown")
            except KeyError:
                pass
            else:
                raise AssertionError("unknown token")
print("same name: distinct stable choices, unknown denied")
from observer_guard import Grant, Observer, Subscription
from unittest.mock import Mock
grant = Grant("vault.summary", "device", "alpha", "local", float("inf"))
reading = dict(source="Vault", project="alpha", repository="org/repo", files=12, bytes=120,
               worktrees=1, partial=False, captured=100, tools=dict(git="available",python="unknown",node="missing"))
collect = Mock(return_value=reading)
guard = Observer(grant, lambda _: True, collect)
sub = Subscription(guard)
assert sub.poll() == reading and sub.poll() is None
sub.cancel()
def reject(callback):
    try:
        callback()
    except PermissionError:
        return
    raise AssertionError("late observation")
reject(sub.poll)
assert collect.call_count == 2
def interrupted(*args):
    pending.cancel()
    return reading
late = Mock(side_effect=interrupted)
pending = Subscription(Observer(grant, lambda _: True, late))
reject(pending.poll)
reject(pending.poll)
assert pending.last is None and late.call_count == 1
never = Mock(side_effect=AssertionError("collector must not run"))
reject(lambda: Observer(grant, lambda _:True, never).read("vault.summary","device","other","local"))
expired = Grant("vault.summary", "device", "alpha", "local", 0)
reject(Subscription(Observer(expired, lambda _:True, never)).poll)
assert not never.called
print("summary 12/120, duplicate suppressed, revoked during poll, late reply dropped, no restart")
# A38/39. No provider is loaded. Capture only the kind of read, never a URL.
from types import SimpleNamespace
available = True
allowed = True
accesses = []
def adapter(script, **kwargs):
    if script.startswith("hosts="):
        accesses.append("catalog")
        return [("pi","test","sensor.temp","temperature","online")] if available else []
    if script.startswith("entities="):
        accesses.append("group")
        return [{"unit":"°C","count":1}]
    assert script.startswith("entity=")
    accesses.append("individual")
    return "°C", [(99100,23.5)]
with patch.object(targets,"settings",SimpleNamespace(hosts=())), patch.object(targets,"history") as history, patch.object(targets.consent,"scope") as permission:
    permission.side_effect = lambda *args: {"project_scopes":{"read":allowed}}
    history.return_value.remote.side_effect = adapter
    item, = targets.route("home.list","test",None)["items"]
    device = item["group"]
    target = item["id"]
    row = targets.route("home.sensor","test",target)["data"]
    assert row["latest"] == 23.5 and row["count"] == 1
    assert len(targets.route("home.device","test",device)["data"]["readings"]) == 1
    available = False
    for action, identifier in (("home.sensor",target),("home.device",device)):
        try:
            targets.route(action,"test",identifier)
        except KeyError:
            pass
        else:
            raise AssertionError("removed target")
    assert accesses.count("group")==1 and accesses.count("individual")==1
    before = len(accesses)
    allowed = False
    reject(lambda: targets.route("home.device","test",device))
    assert len(accesses)==before
print("authorized sensor and group, removed and revoked selections denied")
old.time.time = lambda: 100000
cases, desktop = json.load(sys.stdin)
for rows, new in zip(cases, desktop):
    if not rows:
        try:
            old.summarize([])
        except ValueError:
            assert new['count']==0 and new['latest'] is None and not new['recent']
            continue
        raise AssertionError('empty')
    before = old.summarize(rows)
    assert before['count'] == new['count']
    assert [before['updated'], before['latest']] == new['latest']
    assert [before['when'], before['peak']] == new['peak']
    assert before['median'] == new['median']
    report = old.report(before)
    assert ('无法判断' not in report) == new['recent']
    assert new['spike'] == (('至少 30' in report) if new['recent'] else None)
"""
for variant, repo in zip(("PUBLIC", "INTERNAL"), sys.argv[2:4], strict=True):
    rev = pin[variant]
    with tempfile.TemporaryDirectory() as work:
        root = Path(work)
        home = root / "empty"
        home.mkdir()
        for name in git(repo, "ls-tree", "--name-only", rev).decode().splitlines():
            if name.endswith(".py") or name == "home.example.json":
                (root / name).write_bytes(git(repo, "show", rev + ":" + name))
        env = {k: os.environ[k] for k in ("SystemRoot", "PATH")}
        env.update(USERPROFILE=str(home), APPDATA=str(home), LOCALAPPDATA=str(home),
                   WITCHUP_ASSISTANT_HOME=str(home), TEMP=work, TMP=work, PYTHONPATH=str(vault))
        args = dict(cwd=root, env=env, check=True, timeout=60)
        subprocess.run([sys.executable, "-B", "-X", "utf8", "-c", check],
                       input=json.dumps([cases, desktop]), text=True, **args)
        print(variant, rev, "CPU 5 cases: 4 matched, empty rejected vs explicit no reading", flush=True)
        subprocess.run([sys.executable, "-B", "-X", "utf8", "-m", "unittest", "test_guard",
                        "test_binding", "test_observer", "test_targets", "test_vault",
                        "test_home_config", "test_home"], **args)
