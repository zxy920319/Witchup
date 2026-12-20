"""Legacy project lifecycle and paged search with disposable roots and a memory DB."""
import sys
import sqlite3
import tempfile
from pathlib import Path
from unittest.mock import patch
sys.path.insert(0, str(Path(sys.argv[1]).resolve()))
from witchup_vault import business as old

with tempfile.TemporaryDirectory() as tmp, patch.object(old.ops, "audit"), patch.object(old.core, "DATA", Path(tmp)):
    a, b = Path(tmp)/"alpha", Path(tmp)/"beta"
    a.mkdir()
    b.mkdir()
    args = {"project": "demo", "root": str(a)}
    assert old.dispatch("project_save", args)["project"]["version"] == 1
    assert old.dispatch("project_save", args)["code"] == "conflict"
    args.update(root=str(b), version=1)
    assert old.dispatch("project_save", args)["project"]["version"] == 2
    args["version"] = 2
    archived = old.dispatch("project_archive", args)["project"]
    assert archived["archived"] and archived["version"] == 3 and b.is_dir()
    assert old.dispatch("projects", {})["projects"]["demo"] == archived

def fixture():
    db = sqlite3.connect(":memory:")
    db.execute("CREATE TABLE files(directory INTEGER, path TEXT, size INTEGER)")
    db.executemany("INSERT INTO files VALUES(0,?,1)", [(f"x\\{i:03}.txt",) for i in range(101)])
    return db

with patch.object(old, "database", fixture):
    pages = [old.search({"offset": n}) for n in (0, 50, 100, 150)]
    assert [len(p["items"]) for p in pages] == [50, 50, 1, 0]
    assert len({i["path"] for p in pages for i in p["items"]}) == 101
    for name in ("..\\", "C:\\", ".git\\", "\\\\server"):
        assert old.search({"path": name})["items"] == []
print("legacy project versions 1/2/3, stale update rejected, archive retains root, 101 unique entries")
