"""Legacy operation ID and duplicate dispatch, no actual file movement or authorization."""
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
