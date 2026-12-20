"""Disposable command-side control for cache review. Never use user caches."""
from pathlib import Path
import os
import subprocess
import sys
import tempfile


def snapshot(root):
    entries = {}
    for path in root.rglob("*"):
        if path.is_symlink() or path.is_junction():
            raise ValueError("unexpected link")
        if path.is_file():
            assert path.stat().st_nlink == 1
            entries[path.relative_to(root)] = path.stat().st_size
    return entries


def check(tool):
    with tempfile.TemporaryDirectory(prefix="witchup-cache-control-") as raw:
        root = Path(raw).resolve(strict=True)
        cache = root / "cache"
        cache.mkdir()
        (root / "empty").touch()
        sentinel = root / "outside.txt"
        sentinel.write_bytes(b"keep")
        env = {name: os.environ[name] for name in ("SystemRoot", "WINDIR")}
        for name in ("HOME", "USERPROFILE", "APPDATA", "LOCALAPPDATA", "TEMP", "TMP"):
            env[name] = str(root)
        env.update(PATH=str(Path(env["SystemRoot"]) / "System32"), PIP_CONFIG_FILE=os.devnull,
                   PYTHONDONTWRITEBYTECODE="1", UV_PYTHON_DOWNLOADS="never")
        if not __debug__:
            raise RuntimeError("fixture requires checks")
        if tool == "pip":
            command = [sys.executable, "-I", "-B", "-m", "pip", "--isolated",
                       "--disable-pip-version-check", "--cache-dir", str(cache), "cache"]
            probe, action = ["dir"], ["purge"]
            wheel = cache / "wheels" / "sample" / "demo-1-py3-none-any.whl"
            wheel.parent.mkdir(parents=True)
            wheel.write_bytes(b"disposable" * 512)
        elif tool == "uv":
            exe = Path.home() / ".local/bin/uv.exe"
            assert exe.is_file() and not exe.is_symlink()
            command = [str(exe), "--no-config", "--offline", "--cache-dir", str(cache), "cache"]
            probe, action = ["dir"], ["prune"]
        elif tool == "npm":
            node = Path("C:/Program Files/nodejs/node.exe")
            cli = node.parent / "node_modules/npm/bin/npm-cli.js"
            assert node.is_file() and cli.is_file()
            command = [str(node), str(cli), "--offline", "--ignore-scripts", "--no-update-notifier",
                       "--logs-max=0", "--cache", str(cache), "--userconfig", str(root / "empty"),
                       "--globalconfig", str(root / "global")]
            probe, action = ["config", "get", "cache"], ["cache", "verify"]
        else:
            raise ValueError("unsupported")

        def run(args):
            return subprocess.run(command + args, env=env, cwd=root, capture_output=True,
                                  timeout=60, check=True).stdout.decode("utf-8").strip()

        def apply(approved):
            if not approved:
                return
            resolved = Path(run(probe)).resolve(strict=True)
            if resolved != cache or cache.parent != root or cache.is_junction() or cache.is_symlink():
                raise RuntimeError("unexpected tool directory")
            run(action)

        before = snapshot(cache)
        apply(False)
        assert before == snapshot(cache)
        apply(True)
        after = snapshot(cache)
        if tool == "pip":
            assert not wheel.exists()
        assert sentinel.read_bytes() == b"keep"
        print(tool, "cancel unchanged, exit 0, logical delta",
              sum(before.values()) - sum(after.values()), "outside preserved")


if __name__ == "__main__":
    for kind in ("pip", "uv", "npm"):
        check(kind)
