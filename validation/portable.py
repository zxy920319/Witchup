"""V75, A01-A04. Relocated smoke build with its pinned Worker, no installer."""
from pathlib import Path
import hashlib
import os
import shutil
import subprocess
import tempfile
import time
from contextlib import contextmanager
import zipfile


def digest(path):
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").digest()


@contextmanager
def temporary_copy(parent):
    # WebView2 can retain log handles briefly after the desktop has exited.
    temp = tempfile.TemporaryDirectory(prefix="relocate-",dir=parent)
    try:
        yield temp.name
    finally:
        root = Path(temp.name)
        if root.resolve() != root or root.parent != parent or not root.name.startswith("relocate-"):
            raise ValueError("unexpected temporary directory")
        for attempt in range(50):
            try:
                temp.cleanup()
                break
            except PermissionError:
                if attempt == 49:
                    raise
                time.sleep(.2)


def run():
    build = Path("target/debug").resolve(strict=True)
    names = ("witchup-desktop.exe", "witchup-file-worker.exe")
    with temporary_copy(build.parent) as temp:
        base = Path(temp)
        pack = base / "probe.zip"
        install = base / "桌面 测试"
        install.mkdir()
        with zipfile.ZipFile(pack, "x") as archive:
            for name in names:
                archive.write(build/name, name)
        with zipfile.ZipFile(pack) as archive:
            for name in names:
                with archive.open(name) as source, (install/name).open("xb") as dest:
                    shutil.copyfileobj(source,dest)
                assert digest(build/name) == digest(install/name)
        exe = install/names[0]
        worker = install/names[1]
        assert b"witchup-smoke-" in exe.read_bytes(), "use the dedicated smoke build"
        env = {k: os.environ[k] for k in ("SystemRoot","ProgramFiles","ProgramFiles(x86)",
               "TEMP","TMP","USERPROFILE","LOCALAPPDATA","APPDATA","ComSpec","SystemDrive")}
        env.update(WEBVIEW2_USER_DATA_FOLDER=str(base/"web"),WITCHUP_TEST_STAGE="1",
                   PATH=str(Path(os.environ["SystemRoot"])/"System32"))
        check = subprocess.run([exe,"doctor"], cwd=install, env=env, capture_output=True, timeout=15)
        assert check.returncode == 0 and b"Worker=true" in check.stdout
        assert b"Client=false" in check.stdout
        print("relocated doctor OK without optional client",flush=True)
        client = install / "witchup-client.exe"
        with client.open("xb") as dest:
            dest.write(b"not an executable")
        check = subprocess.run([exe,"doctor"], cwd=install, env=env, capture_output=True, timeout=15)
        assert check.returncode == 0 and b"Client=false" in check.stdout
        print("invalid client rejected, local inventory still available", flush=True)
        if os.environ.get("WITCHUP_CLIENT_SHA256"):
            assert digest(build/client.name).hex() == os.environ["WITCHUP_CLIENT_SHA256"].lower()
            shutil.copyfile(build/client.name, client)
            check = subprocess.run([exe,"doctor"], cwd=install, env=env, capture_output=True, timeout=15)
            assert check.returncode == 0 and b"Client=true" in check.stdout
            print("pinned client verified without execution", flush=True)
        proc = subprocess.run([exe], cwd=install, env=env, creationflags=subprocess.CREATE_NO_WINDOW,
                              capture_output=True,timeout=60)
        assert proc.returncode == 0, ("relocated smoke",proc.returncode)
        print("relocated smoke OK",flush=True)
        with worker.open("ab") as out:
            out.write(b"fixture")
        check = subprocess.run([exe,"doctor"], cwd=install, env=env, capture_output=True, timeout=15)
        assert check.returncode == 3 and b"Worker=false" in check.stdout
        print("tampered Worker refused",flush=True)


if __name__ == "__main__":
    run()
