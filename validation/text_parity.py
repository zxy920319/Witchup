"""Legacy edit functions inside a disposable root. Dialog decisions are simulated."""
import sys
import tempfile
from pathlib import Path
from unittest.mock import patch
sys.path.insert(0, str(Path(sys.argv[1]).resolve()))
from witchup_vault import edits as old

with tempfile.TemporaryDirectory(prefix="edit-sample-") as tmp, \
        patch.object(old.ops, "ROOT", Path(tmp)/"scratch"), patch.object(old.ops, "rules", return_value=[]), \
        patch.object(old.ops, "audit"), patch.object(old.api, "verify_person", return_value=True), \
        patch.object(old.api, "projects", return_value={"demo": {"version": 1}}):
    root = Path(tmp)
    old.ops.ROOT.mkdir()
    for suffix in sorted(old.TEXT):
        item = root / ("file" + suffix)
        item.write_text("example")
        assert old.read(root, item.name)["text"] == "example"
    assert len(old.TEXT) == 16
    a, b = root/"a.txt", root/"b.md"
    a.write_text("private-test-marker-123")
    b.write_text("old")
    for name in ("token.txt", ".hidden.md", "file.exe", "config.toml", "..\\escape.md"):
        try:
            old.target(root, name)
        except (ValueError, OSError):
            continue
        raise AssertionError("unprotected")
    record = old.load(old.analyze(root, {"project": "demo", "files": [a.name, b.name]})["analysis"])
    changes = {a.name: "new-a", b.name: "new-b"}
    preview = old.preview(root, {"changes": changes}, record)
    assert len(preview["diffs"]) == 2 and b.read_text() == "old"
    assert "private-test-marker-123" in preview["diffs"][a.name]
    assert "new-b" in preview["diffs"][b.name]
    plan = old.load(preview["plan"])
    for item in plan["files"]:
        assert old.sha((root/item["name"]).read_bytes()) == item["sha256"]
        assert old.sha(changes[item["name"]].encode()) == item["after"]
    b.write_text("external")
    try:
        old.execute(root, "edit_apply", plan)
    except FileExistsError:
        pass
    else:
        raise AssertionError("stale edit")
    b.write_text("old")
    assert old.execute(root, "edit_apply", plan)["state"] == "applied"
    b.write_text("user")
    try:
        old.execute(root, "edit_rollback", plan)
    except FileExistsError:
        pass
    else:
        raise AssertionError("user edit")
    assert b.read_text() == "user"
    b.write_text("new-b")
    assert old.execute(root, "edit_rollback", old.load(preview["plan"]))["state"] == "rolled_back"
    assert a.read_text() == "private-test-marker-123" and b.read_text() == "old"
print("legacy analysis, two diffs, stale application, protected later edits and DPAPI recovery passed")
