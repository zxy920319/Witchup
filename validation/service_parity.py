"""Use only synthetic in-memory legacy service state. Never run old startup."""
from pathlib import Path
import sys
import threading
from types import SimpleNamespace
from unittest.mock import patch
sys.path.insert(0, str(Path(sys.argv[1]).resolve()))
from witchup_vault import background as old

instance = old.Service.__new__(old.Service)
instance.data = {"available": True, "created": 500, "files": 23}
instance.full = 0
instance.worker = None
instance.jobs = {}
instance.cancel = threading.Event()
for op in ("health", "status", "capabilities"):
    reply = instance.dispatch(op)
    assert reply["code"] == "ok" and not reply["running"]
    assert {"snapshot", "cancel", "job", "startup"} <= set(reply["actions"])
instance.worker = SimpleNamespace(is_alive=lambda: True)
instance.jobs["5"] = {"state": "running"}
assert instance.dispatch("status")["running"] == ["5"]
assert instance.dispatch("stop")["code"] == "busy"
assert instance.dispatch("cancel", id="6")["code"] == "unknown_job"
with patch.object(old, "audit"):
    instance.dispatch("cancel", id="5")
assert instance.cancel.is_set()
instance.jobs["5"]["state"] = "cancelled"
assert instance.dispatch("job", id="5")["job"]["state"] == "cancelled"
assert instance.dispatch("snapshot")["snapshot"]["files"] == 23
assert instance.dispatch("bogus")["code"] == "unknown_action"
print("legacy ready/busy, actions, unknown job, cancellation, snapshot, unknown action OK")
