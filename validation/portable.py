"""V75, A01-A04. Relocated smoke build with its pinned Worker, no installer."""
from pathlib import Path
import hashlib
import os
import shutil
import sqlite3
import subprocess
import sys
import uuid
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
    names = ("WuMode.exe", "WuMode-File-Worker.exe")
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
        env.update(WEBVIEW2_USER_DATA_FOLDER=str(base/"web"),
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


def retired_staging():
    """Open a fresh profile and reopen an interrupted legacy queue."""
    exe = Path("target/debug/WuMode.exe").resolve(strict=True)
    assert b"witchup-smoke-" in exe.read_bytes(), "requires the smoke build"
    with temporary_copy(exe.parent.parent) as work:
        root = Path(work)
        env = dict(os.environ, TEMP=work, TMP=work, WEBVIEW2_USER_DATA_FOLDER=str(root / "web"))
        env.pop("WITCHUP_TEST_REOPEN", None)

        def launch():
            subprocess.run([exe, "--backup-review-smoke"], env=env, check=True, timeout=45)

        launch()
        print("Fresh profile rejected the retired command and opened backup review", flush=True)
        key = uuid.uuid4().hex
        env["WITCHUP_TEST_REOPEN"] = key
        state = root / ("witchup-smoke-" + key)
        state.mkdir()
        db = state / "witchup.db"
        with sqlite3.connect(db) as conn:
            conn.executescript("""
                CREATE TABLE staging_items(plan BLOB NOT NULL,item BLOB NOT NULL,phase TEXT NOT NULL,
                    object BLOB,PRIMARY KEY(plan,item));
                INSERT INTO staging_items VALUES(x'01',x'02','intent',NULL),
                    (x'01',x'03','verified',x'04'),(x'01',x'05','queued',NULL);
                CREATE TABLE cache_rehearsal(source BLOB PRIMARY KEY,plan BLOB NOT NULL);
                INSERT INTO cache_rehearsal VALUES(x'01',x'02');
            """)
        conn.close()
        files = {"source": b"original", "complete": b"original", "partial": b"orig"}
        for name, data in files.items():
            (root / name).write_bytes(data)
        for _ in range(2):
            launch()
            for name, data in files.items():
                assert (root / name).read_bytes() == data
            with sqlite3.connect(db) as conn:
                assert conn.execute("SELECT phase FROM staging_items ORDER BY item").fetchall() == [
                    ("intent",), ("verified",), ("queued",)]
                assert conn.execute("SELECT hex(plan) FROM cache_rehearsal").fetchall() == [("02",)]
                conn.execute("SELECT count(*) FROM scans")
            conn.close()
        print("Two restarts left the files and legacy queue unchanged")

if __name__ == "__main__":
    if sys.argv[1:] == ["--retired-staging"]:
        retired_staging()
    else:
        run()
