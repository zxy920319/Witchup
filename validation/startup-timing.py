"""Windows smoke builds only. Run before/after binaries against identical fresh profiles."""
import argparse
import contextlib
import os
from pathlib import Path
import shutil
import sqlite3
import subprocess
import tempfile
import time
import uuid


def fixture(root, count):
    with contextlib.closing(sqlite3.connect(root / "wumode.db")) as db:
        db.executescript("""
            CREATE TABLE scans(id INTEGER PRIMARY KEY AUTOINCREMENT, started INTEGER DEFAULT(unixepoch()),
                status TEXT NOT NULL,pid INTEGER,birth INTEGER,files INTEGER DEFAULT 0,bytes INTEGER DEFAULT 0,
                allocated INTEGER,excluded INTEGER DEFAULT 0,links INTEGER DEFAULT 0,
                offline INTEGER DEFAULT 0,errors INTEGER DEFAULT 0);
            INSERT INTO scans(id,status,files,bytes) VALUES(1,'running',0,0),(2,'complete',1,42);
        """)
    with contextlib.closing(sqlite3.connect(root / "inventory.db")) as db:
        db.executescript("""
            CREATE TABLE entries(run INTEGER,path TEXT,bytes INTEGER,allocated INTEGER,category TEXT,
                digest BLOB,PRIMARY KEY(run,path));
            CREATE TABLE locations(run INTEGER,entry INTEGER,stamp BLOB NOT NULL,advice TEXT NOT NULL,
                PRIMARY KEY(run,entry));
            CREATE TABLE checkpoint(run INTEGER PRIMARY KEY,files INTEGER,bytes INTEGER);
            INSERT INTO entries VALUES(2,'retained',42,42,'other',NULL);
        """)
        db.execute("""
            WITH RECURSIVE seq(i) AS (SELECT 1 WHERE ?>0 UNION ALL SELECT i+1 FROM seq WHERE i<?)
            INSERT INTO entries SELECT 1,printf('synthetic/%08d/%012d.bin',i%503,i),
                (i*7919)%65537,4096,'other',NULL FROM seq
        """, (count, count))
        db.executescript("""
            INSERT INTO locations SELECT run,rowid,zeroblob(32),'fixture' FROM entries;
            CREATE INDEX by_size ON entries(run,bytes DESC,path);
            CREATE INDEX by_digest ON entries(run,digest);
            INSERT INTO checkpoint VALUES(2,1,42);
        """)


@contextlib.contextmanager
def smoke_scope():
    # Keep WebView2's own scratch files outside our DB directory. WebView2
    # subprocesses can still be releasing handles after the desktop exits.
    key = uuid.uuid4().hex
    parent = Path(tempfile.gettempdir()).resolve()
    folder = parent / ("witchup-smoke-" + key)
    folder.mkdir()
    try:
        yield key, folder
    finally:
        if folder.resolve() != parent / ("witchup-smoke-" + key):
            raise RuntimeError("redirected smoke scope")
        shutil.rmtree(folder)


def measure(exe, root):
    with smoke_scope() as (key, folder):
        shutil.copytree(root, folder, dirs_exist_ok=True)
        env = dict(os.environ, WUMODE_TEST_REOPEN=key)
        start = time.perf_counter()
        proc = subprocess.Popen([exe, "--startup-timing"], env=env)
        try:
            while not (folder / "startup.ready").exists():
                if proc.poll() is not None or time.perf_counter() - start > 600:
                    raise RuntimeError(f"window not ready, exit={proc.returncode}")
                time.sleep(.01)
            ready = time.perf_counter() - start
            with contextlib.closing(sqlite3.connect(folder / "inventory.db")) as db:
                pending = "SELECT EXISTS(SELECT 1 FROM entries WHERE run=1)"
                busy = db.execute(pending).fetchone()[0]
                while db.execute(pending).fetchone()[0]:
                    if proc.poll() is not None or time.perf_counter() - start > 600:
                        raise RuntimeError("stale entries remain")
                    time.sleep(.05)
                done = time.perf_counter() - start
                assert db.execute("SELECT run,path FROM entries").fetchall() == [(2, "retained")]
                assert db.execute("SELECT run FROM locations").fetchall() == [(2,)]
                assert db.execute("SELECT * FROM checkpoint").fetchall() == [(2, 1, 42)]
            with contextlib.closing(sqlite3.connect(folder / "wumode.db")) as db:
                assert db.execute("SELECT status FROM scans WHERE id=1").fetchone() == ("interrupted",)
        finally:
            (folder / "startup.checked").touch()
            proc.wait(timeout=20)
        if proc.returncode:
            raise RuntimeError(f"smoke exit {proc.returncode}")
        print(f"{exe}: responsive={ready:.3f}s stale_at_ready={busy} verified_clean={done:.3f}s", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binaries", type=Path, nargs="+")
    parser.add_argument("--rows", type=int, default=250000)
    parser.add_argument("--repeat", type=int, default=3)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as folder:
        fixture(Path(folder), args.rows)
        for i in range(args.repeat):
            for exe in args.binaries[::1 if i % 2 == 0 else -1]:
                measure(exe.resolve(), Path(folder))
