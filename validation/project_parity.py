"""Legacy project lifecycle and paged search with disposable roots and a memory DB."""
import sys
import os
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
    with patch.object(old.core.Studio, "drives", return_value=[a,b]):
        local = old.dispatch("device", {})
        assert local["host"].casefold() == os.environ["COMPUTERNAME"].casefold()
        assert len(local["disks"]) == 2
    for name in ("demo", "unregistered"):
        with patch.object(old,"database",side_effect=AssertionError("unexpected query")):
            try:
                old.dispatch("files", {"project":name})
            except ValueError:
                continue
            raise AssertionError("archived or unregistered query")
    print("legacy host verified; no lookup for archived or unknown project")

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

# Feed the same two-volume history and hash fixtures through the real legacy
# dispatcher while keeping its installed on-disk snapshot out of scope.
import runpy
from witchup_vault import background, engine
compare = runpy.run_path(str(Path(__file__).with_name("compare.py")))
original = engine.history
finish = engine.Duplicates.finish
seen = []

def snapshots(scope, now, values, folder):
    points, changes = original(scope, now, values, folder)
    rows = [[scope, path, delta, "", ""] for path, delta, _ in changes]
    with patch.object(background, "snapshot", return_value={"growth":rows}):
        assert old.dispatch("growth", {})["items"] == rows
    seen.append(("delta", sum(r[2] for r in rows)))
    return points, changes

def duplicates(index):
    rows = list(finish(index))
    with patch.object(background, "snapshot", return_value={"dupes":rows}):
        assert old.dispatch("duplicates", {})["items"] == rows
    seen.append(("groups",len(rows)))
    return rows

with patch.object(engine, "history", snapshots), patch.object(engine.Duplicates, "finish", duplicates):
    compare["trend"]()
    compare["daily"]()
assert seen == [("delta",0),("delta",-3989)]*2 + [("groups",3),("groups",2)]
print("project index, observer and scan agree; legacy growth and duplicate dispatch verified")
