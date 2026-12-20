"""Legacy application and cache review with synthetic registry and process inputs."""
import ast
import os
from pathlib import Path
import runpy
import sys
import tempfile
from types import SimpleNamespace
from unittest.mock import Mock, patch

pin = runpy.run_path(str(Path(__file__).with_name("migration.py")))
repo = Path(sys.argv[1]).resolve()
sys.path.insert(0, str(repo))
from witchup_vault import controls, ops, services


def methods(file, names):
    module = ast.parse(pin["git"](repo, "show", f"{pin['VAULT']}:witchup_vault/{file}.py"))
    parts = [n for n in ast.walk(module) if isinstance(n, ast.FunctionDef) and n.name in names]
    assert len(parts) == len(names)
    return compile(ast.Module(parts, []), file, "exec")


class Key:
    def __init__(self, value):
        self.value = value

    def __enter__(self):
        return self

    def __exit__(self, *_):
        pass


def read(key, name):
    if name not in key.value:
        raise OSError("missing")
    return key.value[name], 1


records = [
    dict(DisplayName="<svg onload=alert()>", Publisher="Fixture", InstallLocation=r'"C:\Demo"'),
    dict(DisplayName="Unknown"),
    dict(SystemComponent=1, DisplayName="Hidden"),
    {},
]
reg = SimpleNamespace(
    HKEY_LOCAL_MACHINE=0, HKEY_CURRENT_USER=1,
    OpenKey=lambda parent, name: Key(records[name]) if isinstance(parent, Key) else Key(records),
    EnumKey=lambda root, i: i, QueryInfoKey=lambda root: (len(root.value),), QueryValueEx=read)
env = {}
exec(methods("controls", ["installed"]), env)
with patch.dict(sys.modules, winreg=reg):
    apps = env["installed"]()
assert apps == [("<svg onload=alert()>", "", r"C:\Demo", "Fixture", 0), ("Unknown", "", "", "", 0)]
with tempfile.TemporaryDirectory() as raw, patch.object(ops, "ROOT", Path(raw)/"state"):
    base = Path(raw)
    ui = Mock()
    ui.snapshot = {"apps": apps}
    env = dict(sv=services, row=lambda *a: a, size=str, date=str, os=Mock())
    exec(methods("maintenance", ["apps_page"]), env)
    env["apps_page"](ui)
    assert "不直接删除" in ui.info.call_args.args[0]
    assert len(ui.table.call_args.args[1]) == 1
    env["os"].startfile.assert_not_called()
    ui.table.call_args.args[2][0][1]()
    env["os"].startfile.assert_called_once_with("ms-settings:appsfeatures")
    print("legacy known and missing publisher, incomplete row omitted, settings only by request")

    demo = base / "demo" / "中文"
    demo.mkdir(parents=True)
    other = demo.with_name("中文2")
    other.mkdir()
    snapshot = {"apps": [(p.name, "", str(p), "", 0) for p in (demo, other)]}
    proc = SimpleNamespace(pid=42, info=dict(name="one.exe", exe=str(demo/"bin"/"one.exe")),
                           open_files=lambda: [])
    for now, active in [(100, [proc]), (101, [])]:
        with patch.object(services.psutil, "process_iter", return_value=active), \
             patch.object(services.time, "time", return_value=now):
            services.observe([], set())
            review = services.app_review(snapshot)
            assert [r[3] for r in review] == [100, 0]
            assert review[0][4] == "观测到运行"
    print("legacy last observation retained after exit, adjacent directory not matched")

    local = base / "cache-sample"
    uv = base / ".local/bin/uv.exe"
    uv.parent.mkdir(parents=True)
    uv.touch()
    with patch.object(controls, "L", local), patch.object(controls, "H", base), \
         patch.object(controls, "running", return_value={str(i): [] for i in range(8)}), \
         patch.dict(os.environ, {}, clear=False):
        for tool, rel, action in [("pip","pip/Cache","purge"),("uv","uv/cache","prune"),
                                  ("npm","npm-cache","verify")]:
            for key in ("PIP_CACHE_DIR", "UV_CACHE_DIR", "NPM_CONFIG_CACHE"):
                os.environ.pop(key, None)
            root = local / rel
            (root/"nested").mkdir(parents=True)
            (root/"nested/sample").write_bytes(b"fixture")
            (root/".env").write_bytes(b"private")
            os.link(root/".env", root/"alias")
            def contents():
                return {p.relative_to(root): p.read_bytes() for p in root.rglob("*") if p.is_file()}
            original = contents()
            with patch.object(controls, "invoke", return_value=str(root)) as invoke:
                command, path, ino = controls.plan(tool)
                assert path == root and command[-1] == action and ino == root.stat().st_ino
                assert all(c.args[0][-1] == "dir" for c in invoke.call_args_list)
            assert contents() == original
        uv.unlink()
        try:
            controls.plan("uv")
        except RuntimeError as err:
            assert "未找到" in str(err)
        else:
            raise AssertionError("missing uv accepted")
    print("legacy 3 dry plans, no commands or changes, missing uv explained")
