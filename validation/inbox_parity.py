"""T-V01. Actual legacy summary and quota renderers, synthetic device state only."""
from pathlib import Path
from types import SimpleNamespace
import sys
from unittest.mock import Mock, patch

sys.path.insert(0,str(Path(sys.argv[1]).resolve()))
from witchup_vault.collaboration import Collaboration
from witchup_vault import workspace

p = Collaboration.__new__(Collaboration)
p.service = object()
p.status = "online"
p.policy = SimpleNamespace(enabled=True, pending={})
p.device = p.window = None
p.app = Mock()
p.summary = Mock()
p.indicator = Mock()
meter,text,pct = Mock(),Mock(),Mock()
meter.winfo_width.return_value=100
panel = SimpleNamespace(usage_views=[("C:/",meter,text,pct)])
for count,running,free in [(2,True,40),(1,False,30),(0,False,None)]:
    p.run = SimpleNamespace(state="running",local_paused=False,remote_paused=False,
                            r=SimpleNamespace(task="fixture")) if running else None
    p.policy.pending = {str(n):object() for n in range(count)}
    p.refresh()
    line = p.summary.set.call_args.args[0]
    assert f"待批 {count}" in line and ("运行中" in line)==running
    assert p.app.tray.title==line
    with patch.object(workspace.shutil,"disk_usage",
                      side_effect=OSError() if free is None else None,
                      return_value=(100<<30,(100-(free or 0))<<30,(free or 0)<<30)):
        workspace.Workspace.capacity(panel)
    assert text.configure.call_args.kwargs["text"]==(
        "容量不可用" if free is None else f"可用 {free} / 100 GiB")
assert p.app.update_inbox.call_count==3
print("legacy pending 2/1/0, running 1/0/0, free 40/30/offline; tray in sync")

# T-V05. One offline drive must not hide another drive or retain stale usage.
views = [(drive, Mock(), Mock(), Mock()) for drive in ("C:/", "D:/")]
for _, meter, _, _ in views:
    meter.winfo_width.return_value = 100
for online in (True, False, True):
    def usage(path):
        if path == "C:/":
            return (100 << 30, 60 << 30, 40 << 30)
        if not online:
            raise OSError("offline")
        return (200 << 30, 185 << 30, 15 << 30)

    with patch.object(workspace.shutil, "disk_usage", side_effect=usage):
        workspace.Workspace.capacity(SimpleNamespace(usage_views=views))
    for (_, meter, text, pct), available, percent in zip(views, (
        "可用 40 / 100 GiB", "可用 15 / 200 GiB" if online else "容量不可用"
    ), ("60%", "92%" if online else "")):
        assert text.configure.call_args.kwargs["text"] == available
        assert pct.configure.call_args.kwargs["text"] == percent
        if not percent:
            meter.delete.assert_called_with("all")
print("legacy C 60/40, D 185/15 -> offline -> restored")
