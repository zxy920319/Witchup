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
