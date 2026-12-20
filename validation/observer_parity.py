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
