"""Legacy operation ID and duplicate dispatch, synthetic person check and disposable files only."""
from pathlib import Path
import sys
from unittest.mock import patch
sys.path.insert(0, str(Path(sys.argv[1]).resolve()))
from witchup_vault import business as old

ticket = {"kind": "低风险", "size": 7}
plan = old.digest(ticket)
args = {"ticket": ticket, "plan": plan}
with patch.object(old.ops, "hold", return_value=8) as hold, \
        patch.object(old.ops, "check_ticket", return_value="sample.tmp"), \
        patch.object(old, "verify_person", return_value=False) as confirm, \
        patch.object(old.core, "load", return_value={}), \
        patch.object(old.core, "save"), patch.object(old.ops, "audit"):
    assert old.operate("cleanup_apply", dict(args, plan="forged", confirmed=True))["code"] == "invalid_plan"
    assert old.operate("cleanup_apply", dict(args, confirmed=True))["code"] == "denied"
    hold.assert_not_called()
    confirm.return_value = True
    expected = old.operate("cleanup_apply", args)
    assert old.operate("cleanup_apply", args) == expected
    assert old.dispatch("operation", {"id": plan}) == expected
    hold.assert_called_once()
print("legacy mock denied fake confirmations and moved once under repeated dispatch")

import os
import tempfile
import time

with tempfile.TemporaryDirectory() as work, tempfile.TemporaryDirectory() as state, \
        patch.object(old.ops, "ROOT", Path(state)), patch.object(old.core, "DATA", Path(state)), \
        patch.object(old, "verify_person", return_value=True) as confirm:
    root = Path(work)/'selected'
    root.mkdir()
    old.ops.rule(root, "白名单")
    path = root / "sample.tmp"
    path.write_bytes(b"known")
    stamp = time.time() - 31 * 86400
    os.utime(path, (stamp, stamp))
    ticket = old.ops.ticket(path, "低风险")
    args = {"ticket": ticket, "plan": old.digest(ticket)}
    for action, expected_state in [("cleanup_apply", "held"), ("restore", "restored")]:
        result = old.dispatch(action, args)
        assert result["state"] == expected_state
        assert path.exists() == (expected_state == "restored")
        log = old.dispatch("log", {})["items"]
        assert log and old.dispatch(action, args) == result
        assert old.dispatch("operation", {"id": result["operation"]}) == result
        assert old.dispatch("log", {})["items"] == log
        if expected_state == "held":
            absent = root.with_name("detached")
            root.rename(absent)
            assert old.ops.vault()[0]["id"] == result["id"]
            assert old.ops.vault()[0]["state"] == "隔离"
            assert not Path(old.ops.vault()[0]["location"]).exists()
            absent.rename(root)
            assert Path(old.ops.vault()[0]["location"]).is_file()
        args = {"id": result["id"]}
    assert confirm.call_count == 2 and path.read_bytes() == b"known"
    assert old.dispatch("operation", {"id": "missing"})["code"] == "not_found"
print("legacy held/restored once each, persisted operation lookup, no duplicate audit")
