"""Check both historical command surfaces without loading a legacy host or personal files."""
from pathlib import Path
import tempfile
import runpy
import sys
import subprocess
import os

# Track the validation process and all descendants. No limit changes or
# external process enumeration. Only the test invocation is assigned.
if os.environ.get("WITCHUP_COUNT_FIXTURE_CHILDREN") == "1":
    import win32api
    import win32job
    import uuid
    job = win32job.CreateJobObject(None, "witchup-retired-"+uuid.uuid4().hex)
    win32job.AssignProcessToJobObject(job, win32api.GetCurrentProcess())
    def launches():
        info = win32job.QueryInformationJobObject(job, win32job.JobObjectBasicAccountingInformation)
        return info["TotalProcesses"]
else:
    launches = None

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
            before = launches() if launches else None
            proc = subprocess.run([exe, *args], env=env, cwd=work, stdin=subprocess.DEVNULL,
                                  capture_output=True, timeout=15)
            if launches and args != ['doctor']:
                assert launches() == before + 1, (args[0], 'unexpected descendant')
            assert proc.returncode == code, (args[0], proc.returncode)
            assert proc.stdout and not proc.stderr and b"canary" not in proc.stdout
            return proc.stdout.decode("utf8")
        for cmd in commands + ["-Pair","-Check","-Stop"]:
            assert "退役" in run([cmd, "canary"], 4)
        assert "退役" in run(["--legacy-assistant"], 4)
        assert "退役" in run(["--legacy-assistant", "send", "canary"], 4)
        run(["--legacy-assistant", "unknown"], 2)
        run(["doctor", "canary"], 2)
        # A separate synthetic owner is still responsive after retired control
        # and read requests, even when given its exact PID.
        with subprocess.Popen([sys.executable, "-I", "-B", "-c",
                               "import sys;print('ready',flush=True);print(sys.stdin.readline().strip())"],
                              env=env, cwd=work, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                              stderr=subprocess.PIPE) as peer:
            try:
                assert peer.stdout.readline().strip() == b"ready"
                for cmd in ("end","stop","read","inspect"):
                    assert "退役" in run([cmd,str(peer.pid)],4)
                    assert peer.poll() is None
                reply, error = peer.communicate(b"alive", timeout=5)
                assert peer.returncode == 0 and reply.strip()==b"alive" and not error
            finally:
                if peer.poll() is None:
                    peer.stdin.close()
                    peer.wait(timeout=5)
        print(variant, "synthetic peer unaffected by four retired requests")
        assert not list(Path(work).iterdir())
        if launches:
            print(variant, "24 legacy and invalid invocations, zero descendants")
        assert "Worker=true" in run(["doctor"], 0)
        print(variant, rev, "18 retired, 2 invalid, doctor ready; no payload echo or legacy writes")
