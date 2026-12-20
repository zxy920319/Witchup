"""Replay pinned Vault runtime decisions without inspecting any personal process."""
import ast
import os
from pathlib import Path
import subprocess
import sys
from types import SimpleNamespace
from unittest.mock import Mock

REV = "96d49c787e21f0d4d57f4f21fabd0e477ac00d46"
tree = ast.parse(subprocess.check_output(
    ["git", "-C", sys.argv[1], "show", f"{REV}:witchup_vault/runtime_scan.py"]
))
tree.body = [n for n in tree.body if (
    isinstance(n, ast.FunctionDef) and n.name in {"protection", "ancestry", "stop"}
    or isinstance(n, ast.Assign) and n.targets[0].id in {"HOSTS", "PROTECTED"}
)]
process = Mock(pid=17)
process.username.return_value = "fixture"
process.exe.return_value = r"D:\fixture\sample.exe"
process.create_time.return_value = 81
context = ("fixture", {25})
api = dict(os=os, Path=Path, windows=set, guard=lambda: context,
           psutil=SimpleNamespace(Process=lambda _: process))
exec(compile(tree, "runtime_scan", "exec"), api)
protect = api["protection"]
assert protect(process, process.exe(), {17})
assert protect(process, str(Path(os.environ["SystemRoot"]) / "dummy.exe"), set())
assert protect(process, process.exe(), set(), ("fixture", {17}))
assert not protect(process, process.exe(), set())
parent = Mock(pid=25, info={"name": "parent.exe"})
parent.create_time.return_value = 80
assert api["ancestry"](process, {25: parent}, {17: 25}) == [(25, "parent")]
parent.create_time.return_value = 82
assert not api["ancestry"](process, {25: parent}, {17: 25})
assert not api["ancestry"](process, {}, {17: 25})
row = SimpleNamespace(pid=17, started=80, digest="", blocked=False)
assert "变化" in api["stop"](row)
process.kill.assert_not_called()
row.started = 81
assert "退出" in api["stop"](row)
process.kill.assert_called_once_with()
process.wait.assert_called_once_with(3)
row.pid, row.name, row.digest = 0, "sample:1", "a" * 64
models = [(row.name, row.digest, 32, 16), ("keep", "b" * 64, 8, 0)]
api["ollama"] = Mock(side_effect=[models[1:], models, None, models[1:]])
assert "变化" in api["stop"](row)
assert "释放" in api["stop"](row)
assert [c.args for c in api["ollama"].call_args_list if c.args] == [
    ({"model": row.name, "keep_alive": 0, "stream": False},)
]
print("PASS legacy mocked guards/parent/reused pid/single target/model identity and unload")

# Exercise real selection, refresh, persistence and confirmation handlers without tkinter.
import json
import tempfile
import time
from itertools import count

ui = ast.parse(subprocess.check_output(
    ["git", "-C", sys.argv[1], "show", f"{REV}:witchup_vault/runtime_ui.py"]
))
names = {"selection", "changed", "render", "scanned", "toggle", "confirm"}
parts = [n for n in ast.walk(ui) if isinstance(n, ast.FunctionDef) and n.name in names]
assert len(parts) == len(names)
code = compile(ast.Module(parts, []), "legacy runtime", "exec")


def window(folder):
    db = folder / "known_runtime.json"
    selected = []
    tree = Mock()
    tree.get_children.return_value = []
    tree.delete.side_effect = lambda *_: selected.clear()
    tree.selection.side_effect = lambda: list(selected)
    ids = count()
    tree.insert.side_effect = lambda *a, **k: next(ids)
    query = Mock()
    query.get.return_value = ""
    def save(name, value):
        assert name == db.name
        db.write_text(json.dumps(value))
    env = dict(tree=tree, entries={}, query=query, data=[], time=time, stop=Mock(),
               mark=Mock(), detail=Mock(), note=Mock(), size=str, messagebox=Mock(),
               app=Mock(), save=save, known=set(json.loads(db.read_text())) if db.exists() else set())
    exec(code, env)
    return env, selected


with tempfile.TemporaryDirectory() as tmp:
    rows = [SimpleNamespace(pid=i, identity=str(i), detail="fixture", source="fixture",
                            started=0, memory=0, digest="", priority=False, name="sample",
                            blocked="host" if not i else "") for i in range(42)]
    env, selected = window(Path(tmp))
    env["scanned"]((rows, []))
    selected.extend(i for i, row in env["entries"].items() if 1 <= row.pid <= 11)
    env["confirm"]()
    assert "10" in env["messagebox"].showinfo.call_args.args[1]
    env["messagebox"].askyesno.assert_not_called()
    env["app"].worker.assert_not_called()
    env["scanned"](([rows[0]] + rows[12:], []))
    assert env["selection"]() == []
    selected.extend(i for i, row in env["entries"].items() if row.pid == 0)
    env["toggle"]()
    env, selected = window(Path(tmp))
    env["scanned"]((rows, []))
    assert env["known"] == {"0"}
    selected.extend(i for i, row in env["entries"].items() if row.pid == 0)
    env["changed"]()
    env["stop"].configure.assert_called_with(state="disabled")
    env["confirm"]()
    env["messagebox"].askyesno.assert_not_called()
    env["app"].worker.assert_not_called()
    env["toggle"]()
    assert not window(Path(tmp))[0]["known"]
print("legacy 11 rejected, refresh cleared selection, known persisted and revoked, host remained blocked")
