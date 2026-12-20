"""Replay pinned Vault handlers with injected UI and an Explorer spy. No system windows."""
from pathlib import Path
from unittest.mock import Mock
from types import SimpleNamespace
import ast
import sys
import tempfile
import runpy

pin = runpy.run_path(str(Path(__file__).with_name("migration.py")))
repo = Path(sys.argv[1]).resolve()
sys.path.insert(0, str(repo))
from witchup_vault.engine import safe
from witchup_vault.advice import workshop

def module(name):
    return ast.parse(pin["git"](repo, "show", f"{pin['VAULT']}:witchup_vault/{name}.py"))

app, workspace = module("app"), module("workspace")
handlers = [x for x in ast.walk(app) if isinstance(x, ast.FunctionDef)
            and x.name in ("locate", "focus_filter", "help_keys", "activate")]
env = dict(Path=Path, safe=safe, workshop=workshop, controls=SimpleNamespace(SYSTEM=Path("system")),
           messagebox=Mock(), subprocess=Mock(), tree=Mock(), risk=False)
exec(compile(ast.Module(handlers, []), "old keyboard", "exec"), env)
ui = env["self"] = Mock()
ui.locate.side_effect = lambda: env["locate"](ui)
assert env["focus_filter"](ui, None) == "break"
ui.filter_entry.focus_set.assert_called_once()
ui.filter_entry.selection_range.assert_called_once_with(0,"end")
env["help_keys"](ui)
assert "Alt+Home" in env["messagebox"].showinfo.call_args.args[1]
env["messagebox"].reset_mock()
for tree, keys in [(app, ("<F1>", "<Control-f>", "<Escape>", "<Return>")),
                   (workspace, ("<Alt-Home>", "<Control-Shift-E>"))]:
    for key in keys:
        binding = next(c for c in ast.walk(tree) if isinstance(c,ast.Call)
                       and isinstance(c.func,ast.Attribute) and c.func.attr=="bind"
                       and isinstance(c.args[0],ast.Constant) and c.args[0].value==key)
        if key in ("<Alt-Home>", "<Control-Shift-E>", "<Escape>"):
            env.update(q=Mock(), HOME="home")
            fn = eval(compile(ast.Expression(binding.args[1]), "old callback", "eval"), env)
            fn(None)
            if key=="<Escape>":
                env["q"].set.assert_called_once_with("")
ui.show.assert_called_once_with("home")
ui.ai.open.assert_called_once()
with tempfile.TemporaryDirectory() as work:
    path=Path(work)/"parent/child/file with spaces"
    path.parent.mkdir(parents=True)
    path.write_bytes(b"fixture")
    ui.selected.return_value=(None,None,str(path))
    env["activate"](SimpleNamespace(keysym="Return"))
    assert env["subprocess"].Popen.call_args.args[0][1:] == ["/select,", str(path)]
    path.rename(path.with_suffix(".old"))
    env["activate"](SimpleNamespace(keysym="Return"))
    env["subprocess"].Popen.assert_called_once()
    assert env["messagebox"].showinfo.call_args.args[0] == "无法定位"
print("legacy shortcuts 6; spaced path selected once; moved file refused")

# Exercise actual history rendering and stale generation guards without a live provider.
analysis = module("analysis_ui")
callbacks = [n for n in ast.walk(analysis) if isinstance(n, ast.FunctionDef)
             and n.name in ("poll", "reset")]
assert len(callbacks) == 2
factory = ast.parse("def panel():\n    data = None\n    return poll, reset")
factory.body[0].body[1:1] = callbacks
panel = {name:Mock() for name in ("close_session", "analyze", "entry", "model", "clear",
        "target", "add", "output", "text", "status", "picker", "busy", "tabs", "display_time")}
panel.update(generation=1, token=1, kind="ask", history=[], ACTIONS=["home.cpu"],
             selected={}, DEFAULT="fixture")
panel["tabs"].index.return_value = 0
panel["target"].return_value = None
panel["suggestion"] = Mock()
exec(compile(factory, "old panel", "exec"), panel)
poll, reset = panel["panel"]()
for i in range(5):
    panel["question"] = "q" + str(i)
    panel["output"].get_nowait.return_value = dict(data=dict(source="Home", captured=1),
        answer=dict(decision="review", evidence="12", limits="unknown", next="check"))
    poll()
    assert [q for q, _ in panel["history"]] == ["q" + str(j) for j in range(max(0,i-2),i+1)]
reset()
panel["generation"] += 1
poll()
assert not panel["history"] and panel["output"].get_nowait.call_count == 5
panel["close_session"].assert_called_once()
print("legacy analysis panel retained three pairs, reset and ignored late reply")

# Replay the real deferred table fill, keeping the callback pending across a filter edit.
table = next(x for x in ast.walk(app) if isinstance(x, ast.FunctionDef) and x.name == "table")
parts = [x for x in table.body if isinstance(x, ast.FunctionDef)
         and x.name in ("append_rows", "cancel_batch", "fill")]
assert len(parts) == 3
wrapper = ast.parse("def setup():\n    batch_job = None\n    return fill")
wrapper.body[0].body[1:1] = parts
tree = Mock()
tree.after.return_value = "batch-2"
q = Mock()
q.get.side_effect = ["", "new"]
rows = [([f"old-{i}.txt"], "", "", None, {}) for i in range(2000)]
rows.append((["new.txt"], "", "", None, {}))
fixture = dict(tree=tree, q=q, rows=rows, self=SimpleNamespace(page="文件"),
               count=Mock(), blank=Mock(), state=[None, False], select=Mock())
tree.get_children.return_value = []
exec(compile(wrapper, "old table", "exec"), fixture)
fill = fixture["setup"]()
fill()
assert tree.insert.call_count == 400
tree.insert.reset_mock()
tree.get_children.return_value = [str(i) for i in range(400)]
fill()
tree.after_cancel.assert_called_once_with("batch-2")
tree.delete.assert_called_with(*tree.get_children.return_value)
tree.insert.assert_called_once_with("", "end", iid="2000", values=["new.txt"], tags=())
tree.selection_set.assert_called_with("2000")
print("legacy delayed batch cancelled, 1/2001 selected by original index")

# Logical size and allocation are deliberately different.
maintenance = module("maintenance")
callbacks = [n for n in ast.walk(maintenance) if isinstance(n, ast.FunctionDef)
             and n.name in ("flip", "update_preview", "marklow")]
assert len(callbacks) == 3
ui = Mock()
ui.todo = [dict(p="one.tmp", kind="低风险", bytes=12, allocated=8),
           dict(p="two.log", kind="人工复核", bytes=5, allocated=4)]
ui.mark = {"one.tmp", "two.log"}
ui.rows = [[["☑"]], [["☑"]]]
ui.tree.selection.return_value = ("0",)
ui.tree.set.side_effect = lambda *args: "☐"
fixture = dict(self=ui, size=lambda n: str(n) + " B")
exec(compile(ast.Module(callbacks, []), "old cleanup", "exec"), fixture)
ui.update_preview.side_effect = lambda: fixture["update_preview"](ui)
ui.update_preview()
assert "已选 2 项" in ui.summary.set.call_args.args[0]
assert "回收 12 B" in ui.summary.set.call_args.args[0]
fixture["flip"](SimpleNamespace(keysym="space"))
assert ui.mark == {"two.log"} and ui.rows[0][0][0] == "☐"
assert "已选 1 项" in ui.summary.set.call_args.args[0]
assert "回收 4 B" in ui.summary.set.call_args.args[0]
assert "隔离立即回收 0 B" in ui.summary.set.call_args.args[0]
fixture["marklow"](ui)
assert ui.mark == {"one.tmp"}
ui.show.assert_called_once_with("清理预览")
print("legacy selected 2 -> 1, allocated 12 -> 4, explicit low selection and preview")
