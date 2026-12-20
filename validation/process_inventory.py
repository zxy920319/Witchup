"""T-V19/T-V21. Vault scan over five synthetic processes only."""
from pathlib import Path
import sys
from types import SimpleNamespace
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(sys.argv[1]).resolve()))
from witchup_vault import runtime_scan as legacy

fake = []
parents = {}
for pid, parent, start in [(25, 0, 80), (17, 25, 81), (18, 99, 82), (19, 17, 75), (20, 0, 77)]:
    image = None if pid == 20 else r"D:\private\sample.exe"
    proc = Mock(pid=pid, info=dict(name="sample.exe" if image else None, exe=image, memory_info=None))
    proc.username.return_value = "fixture"
    proc.create_time.return_value = start
    proc.cmdline.side_effect = AssertionError("unexpected command line")
    fake.append(proc)
    parents[pid] = parent
net = [SimpleNamespace(status=status, pid=17, laddr=SimpleNamespace(port=port))
       for status, port in [("LISTEN", 3031), ("LISTEN", 3030), ("LISTEN", 3031), ("ESTABLISHED", 4040)]]
with patch.object(legacy, "guard", return_value=("fixture", {25})), \
     patch.object(legacy, "windows", return_value=set()), \
     patch.object(legacy, "ollama", return_value=[]), \
     patch.object(legacy.psutil, "process_iter", return_value=fake), \
     patch.object(legacy.psutil, "net_connections", return_value=net), \
     patch.object(legacy.psutil._psplatform, "ppid_map", return_value=parents):
    rows, warnings = legacy.scan()
assert not warnings and len(rows) == 5
for row in rows:
    assert row.source == ("父进程 sample" if row.pid == 17 else "父进程 未知")
    assert ("TCP 3030,3031" if row.pid == 17 else "TCP 未检测到") in row.detail
    assert "4040" not in row.detail
    assert bool(row.blocked) == (row.pid in (20, 25))
assert rows[-1].name == "未知"
print("legacy parent, listener, missing parent, reused parent, unknown passed")
