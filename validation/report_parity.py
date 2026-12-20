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
