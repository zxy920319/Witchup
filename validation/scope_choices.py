"""Replay old drive and extra-root selection. Never start the scanner."""
import ast
from pathlib import Path
import subprocess
import sys
import tempfile
from types import SimpleNamespace
from unittest.mock import Mock

REV = "96d49c787e21f0d4d57f4f21fabd0e477ac00d46"


def read(module):
    return ast.parse(subprocess.check_output(
        ["git", "-C", sys.argv[1], "show", f"{REV}:witchup_vault/{module}.py"]
    ))


def method(tree, name):
    node, = (n for n in ast.walk(tree) if isinstance(n, ast.FunctionDef) and n.name == name)
    return node


app = read("app")
settings = {}
runs = []


def receive(opts, *_):
    runs.append(opts["disks"])


def save(_, data):
    settings.update(data)


namespace = dict(Path=Path, safe=lambda p: True, gui_scan=receive, save=save)
exec(compile(ast.Module([method(read("Studio"), "unique"), method(app, "start"),
                         method(app, "saveopts")], []), "old scope", "exec"), namespace)
namespace["Studio"] = SimpleNamespace(unique=namespace["unique"])
with tempfile.TemporaryDirectory(dir=Path("target").resolve()) as tmp:
    extra = Path(tmp)
    drive = Path("C:/")
    assert drive.is_dir() and drive.drive != extra.drive
    state = SimpleNamespace(
        busy=False, drive={str(drive): Mock(get=lambda: True), extra.anchor: Mock(get=lambda: False)},
        extra=[extra], opts={"online": Mock()}, roots=[], flows=[], backend=Mock(), mb=Mock(get=lambda: 1),
        message=Mock(), cancel=Mock(), worker=lambda call, *_: call(),
    )
    namespace["start"](state)
    namespace["saveopts"](state)
    assert set(runs[-1]) == {str(drive), str(extra)}
    assert not {"drive", "extra", "disks"}.intersection(settings)
    state.extra.clear()
    namespace["start"](state)
    assert runs[-1] == [str(drive)]
    print("legacy scope 2 then 1, no persisted drive/extra selection, no scan")
