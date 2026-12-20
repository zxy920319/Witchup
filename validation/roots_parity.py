"""Replay old drive selection, stopping at dispatch. Never enumerate a drive."""
from pathlib import Path
import sys
import tempfile
from types import SimpleNamespace
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(sys.argv[1]).resolve()))
from witchup_vault import app, core


def field(value):
    return SimpleNamespace(get=lambda: value)


with tempfile.TemporaryDirectory(prefix="vault-roots-",dir="target") as folder:
    extra = Path(folder).resolve()
    drive = Path("C:/")
    assert extra.drive != drive.drive
    selected = SimpleNamespace(busy=False, drive={str(drive): field(True), extra.anchor: field(False)},
        extra=[str(extra)], roots=[], flows=[], backend=field("local"), mb=field("16"),
        opts={k:field(False) for k in ("models","deep","online","session","hash_models")},
        message=Mock(), worker=lambda run, done, scan: run(), cancel=Mock())
    with patch.object(app,"gui_scan") as request, patch.object(core,"DATA",extra):
        app.Desktop.start(selected)
        assert request.call_args.args[0]["disks"] == [str(drive), str(extra)]
        app.Desktop.saveopts(selected)
        persisted = core.load("settings.json", None)
        assert set(persisted) == {"roots","flows","backend","online"}
        selected.extra.clear()
        app.Desktop.start(selected)
        assert request.call_args.args[0]["disks"] == [str(drive)]
        assert request.call_count == 2
        print("legacy C + extra -> C only, extra absent from saved settings, dispatch intercepted")
