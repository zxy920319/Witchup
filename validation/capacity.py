"""Compare local quota readings without printing user volume sizes or paths."""
import ast
import re
import shutil
import subprocess
import sys
import time
from types import SimpleNamespace
from unittest.mock import Mock

REV = "96d49c787e21f0d4d57f4f21fabd0e477ac00d46"


def legacy(repo):
    source = subprocess.check_output(
        ["git", "-C", repo, "show", f"{REV}:witchup_vault/workspace.py"]
    )
    workspace, = (n for n in ast.parse(source).body
                  if isinstance(n, ast.ClassDef) and n.name == "Workspace")
    method, = (n for n in workspace.body
               if isinstance(n, ast.FunctionDef) and n.name == "capacity")
    readings = {}

    def disk_usage(path):
        if path == "offline":
            raise OSError("fixture unavailable")
        readings[path] = shutil.disk_usage(path + ":\\")
        return readings[path]

    namespace = dict(shutil=SimpleNamespace(disk_usage=disk_usage), time=time,
                     ACCENT=1, INK=2, WARN=3, TEAL=4)
    exec(compile(ast.Module([method], []), "legacy capacity", "exec"), namespace)
    views = [(drive, Mock(), Mock(), Mock()) for drive in ("C", "D", "offline")]
    for _, meter, _, _ in views:
        meter.winfo_width.return_value = 100
    namespace["capacity"](SimpleNamespace(usage_views=views))
    for drive, meter, text, pct in views:
        if drive == "offline":
            pct.configure.assert_called_once_with(text="")
            meter.delete.assert_called_once_with("all")
            text.configure.assert_called_once_with(text="容量不可用")
        else:
            value = readings[drive]
            assert pct.configure.call_args.kwargs["text"] == f"{value.used/value.total:.0%}"
    return readings


def compare(repo):
    run = subprocess.run(
        ["cargo", "test", "--locked", "-p", "witchup-desktop", "capacity_pair",
         "--", "--ignored", "--nocapture"],
        capture_output=True, check=True, timeout=180,
    )
    baseline = legacy(repo)
    rows = re.findall(rb"^quota ([CD]) (\d+) (\d+)\r?$", run.stdout, re.M)
    assert [r[0] for r in rows] == [b"C", b"D"]
    for drive, total, free in rows:
        prior = baseline[drive.decode()]
        assert prior.total == int(total)
        delta = abs(prior.free - int(free))
        used_delta = abs(prior.used - (int(total) - int(free)))
        assert max(delta, used_delta) <= 64 * 1024**2
        print("PASS total matched, free/used delta bytes", delta, used_delta)
    print("PASS simulated unavailable legacy row cleared")


if __name__ == "__main__":
    compare(sys.argv[1])
