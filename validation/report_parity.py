"""Legacy alert and period boundaries without invoking startup or reading settings."""
import datetime
import sys
import tempfile
from pathlib import Path
from unittest.mock import patch
from types import SimpleNamespace
sys.path.insert(0, str(Path(sys.argv[1]).resolve()))
from witchup_vault import services as old

g = 1 << 30
for free, before, n in [(120, None, 0), (100, 120, 1), (99, 120, 2), (100, 99, 0), (99, 99, 1)]:
    assert len(old.alert(free*g, before*g if before else None)) == n
prefs = {}
with tempfile.TemporaryDirectory() as tmp, patch.object(old, "DATA", Path(tmp)), \
        patch.object(old.o, "pref", prefs.get), patch.object(old.o, "setting", prefs.__setitem__), \
        patch.object(old.shutil, "disk_usage", return_value=SimpleNamespace(free=120*g)):
    for i, date in enumerate(("2026-01-31", "2026-02-01", "2026-02-02", "2026-02-02")):
        old.reports({"disks": [{"summary": [i+2]+[0]*7}], "jobs": []}, datetime.date.fromisoformat(date))
    assert len(prefs["reports"]) == 3
    folder = Path(tmp)/"reports"
    assert [len(list(folder.glob(f"*-{p}报.md"))) for p in "日周月"] == [3, 2, 2]
    assert "包含 2 天" in (folder/"2026-01-26-周报.md").read_text(encoding="utf8")
print("legacy alerts=5; daily=3 weekly=2 monthly=2; repeated date deduplicated")

# Invoke only the timer callback. No tray, monitor process, workers or persistent settings.
import ast
import time
from unittest.mock import Mock
tree = ast.parse((Path(sys.argv[1])/"witchup_vault/monitor.py").read_bytes())
tick, = (m for m in ast.walk(tree) if isinstance(m, ast.FunctionDef) and m.name == "tick")
def panel():
    obj = Mock(busy=False, next_poll=0, next_alert=0, roots=[], flows=[])
    obj.notifications.empty.return_value = True
    obj.opts = {"online": Mock()}
    return obj

prefs = {"daily":True,"hour":10}
clock = Mock()
cal = Mock()
ns = dict(sv=old, time=clock, datetime=cal, o=SimpleNamespace(pref=prefs.get,setting=prefs.__setitem__),
          Studio=SimpleNamespace(unique=lambda paths:paths), Path=Path)
exec(compile(ast.Module([tick],[]), "old timer", "exec"), ns)
ui = panel()
for day, offset, busy in [(1,0,False),(1,4000,True),(1,8000,False),(1,9000,False),(2,4000,False)]:
    if offset == 9000:
        assert ui.task.call_count == 1
        ui = panel()
    now = datetime.datetime(2026,2,day,9) + datetime.timedelta(seconds=offset)
    clock.time.return_value = now.timestamp()
    cal.date.today.return_value = now.date()
    clock.localtime.return_value = now.timetuple()
    ui.busy = busy
    ns["tick"](ui)
assert ui.task.call_count == 1 and prefs["ran"] == "2026-02-02"
for limit, delta, cases in [
    (100,20,[(0,120,0),(600,100,1),(4200,99,1),(4800,99,2),(86400,100,2),(87000,99,3)]),
    (110,3,[(0,120,0),(600,117,1),(1200,120,1),(4800,109,2)])
]:
    ui=panel()
    prefs.clear()
    prefs.update(alerts=True,limit=limit,delta=delta)
    with patch.object(old.o,"pref",prefs.get), patch.object(old.o,"setting",prefs.__setitem__), \
            patch.object(old,"time",clock), patch.object(old.shutil,"disk_usage") as disk:
        for offset, free, count in cases:
            clock.time.return_value=100000+offset
            disk.return_value=SimpleNamespace(free=free*g)
            ns["tick"](ui)
            assert ui.notify.call_count == count, (offset,ui.notify.call_count,count)
print("legacy timer: missed hour, busy, restart, next day; default 3 and custom 2 notifications")

# T-V70. Same scan ID, byte delta and issue counts as the native export check.
from witchup_vault import report
with tempfile.TemporaryDirectory() as tmp, patch.object(report.ops,"preferences",return_value={}):
    base = Path(tmp)
    scope = str(base / "fixture")
    stamp = datetime.datetime(2026, 2, 2).timestamp()
    snap = dict(scan_id=6, now=stamp, history={scope:[(stamp-1,4),(stamp,5)]},
                disks=[dict(root=scope, summary=[5,2,0,0,0,0,0,1,3], free=12,
                    rows=[(str(base/"private.tmp"),3,1,0,0,0,0,0,"","旧临时文件","candidate"),
                          (str(base/"secret.txt"),2,1,0,0,0,0,0,"","待核实","keep")])],
                jobs=[(str(base/"task"),0,0,0,"Git 未确认")])
    dest = base / "summary.html"
    report.export(snap, dest)
    body = dest.read_text(encoding="utf-8")
    for marker in ["扫描 6", "变化 +1 B", "读取失败 1 次，跳过 3 项", "Git 未确认",
                   "private.tmp", "secret.txt", "预览候选", "保护规则"]:
        assert marker in body, marker
    assert list(base.iterdir()) == [dest]
    print("legacy export scope 6 delta +1 errors 1 skipped 3, Git note and two findings")
