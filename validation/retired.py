"""Check both historical command surfaces without loading a legacy host or personal files."""
from pathlib import Path
import tempfile
import runpy
import sys
import subprocess
import os

pin = runpy.run_path(str(Path(__file__).with_name("migration.py")))
exe = Path("target/debug/witchup-desktop.exe").resolve(strict=True)
for variant, repo in zip(("PUBLIC", "INTERNAL"), sys.argv[1:], strict=True):
    rev = pin[variant]
    script, source = [pin["git"](repo, "show", rev + ":" + f).decode("utf8")
                      for f in ("Assistant.ps1", "assistant.ts")]
    commands = ["install", "start", "status", "stop", "chat", "terminal", "read",
                "inspect", "send", "end", "pair", "connect", "disconnect"]
    assert all(f"case '{cmd}'" in source for cmd in commands + ["doctor"])
    assert all("[switch]$" + x in script for x in ("Pair","Check","Stop"))
    with tempfile.TemporaryDirectory() as work:
        env = {k: os.environ[k] for k in ("SystemRoot", "ProgramFiles", "ProgramFiles(x86)")}
        env.update(USERPROFILE=work, TEMP=work, TMP=work, LOCALAPPDATA=work, APPDATA=work,
                   WITCHUP_ASSISTANT_HOME=work)
        def run(args, code):
            proc = subprocess.run([exe, *args], env=env, cwd=work, stdin=subprocess.DEVNULL,
                                  capture_output=True, timeout=15)
            assert proc.returncode == code, (args[0], proc.returncode)
            assert proc.stdout and not proc.stderr and b"canary" not in proc.stdout
            return proc.stdout.decode("utf8")
        for cmd in commands + ["-Pair","-Check","-Stop"]:
            assert "退役" in run([cmd, "canary"], 4)
        assert "退役" in run(["--legacy-assistant"], 4)
        assert "退役" in run(["--legacy-assistant", "send", "canary"], 4)
        run(["--legacy-assistant", "unknown"], 2)
        run(["doctor", "canary"], 2)
        assert not list(Path(work).iterdir())
        assert "Worker=true" in run(["doctor"], 0)
        print(variant, rev, "18 retired, 2 invalid, doctor ready; no payload echo or legacy writes")
