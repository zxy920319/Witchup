"""Verify directory grouping on a generated legacy index, never on a user profile."""
from pathlib import Path
import json
import sqlite3
import sys
import tempfile
from unittest.mock import patch

sys.path.insert(0, str(Path(sys.argv[1]).resolve()))
from witchup_vault import engine

with tempfile.TemporaryDirectory() as tmp:
    home = Path(tmp)
    root = home / "Documents/Codex"
    a, b = [root / n / "demo" for n in ("11", "22")]
    for folder in (a, b):
        folder.mkdir(parents=True)
    state = home / ".codex/state_1.sqlite"
    state.parent.mkdir()
    con = sqlite3.connect(state)
    con.executescript("""
        create table threads(id text,cwd text,updated_at integer);
        create table thread_attachments(thread_id text,payload text,created_at integer,attachment_type text);
    """)
    con.executemany("insert into threads values(?,?,?)",
                    [("101", str(a), 1700000000), ("102", str(b), 1700000001)])
    con.executemany("insert into thread_attachments values(?,?,?,?)", [
        ("101", json.dumps({"root":str(a)}), 1700000000, "worktree"),
        ("102", json.dumps({"root":str(a),"hostId":"other"}), 1700000000, "worktree")])
    con.commit()
    con.close()
    before = state.read_bytes()
    with patch.multiple(engine, H=home, W=home/".codex/worktrees", D=root):
        refs, mode, errors = engine.sessions()
    assert errors == 0 and mode == "索引"
    assert set(refs) == {engine.key(a), engine.key(b)}
    for folder, tid in ((a,"101"), (b,"102")):
        assert list(refs[engine.key(folder)]) == [tid]
    assert refs[engine.key(a)]["101"][1] == {"工作目录","附件"}
    assert before == state.read_bytes()
    print("legacy synthetic index only: two same-name roots, repeated local deduplicated, remote ignored")
