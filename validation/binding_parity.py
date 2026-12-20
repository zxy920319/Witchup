"""T-H01/02/03. Legacy discovery with synthetic DPAPI data and no real broker or network."""
import json
import os
from pathlib import Path
import sys
import tempfile
from unittest.mock import Mock, patch
import uuid
import win32crypt

sys.path.insert(0, str(Path(sys.argv[1]).resolve()))
from witchup_vault import consent, connector, read_scope

if not __debug__:
    raise RuntimeError("fixture requires checks")
address = "https://example.invalid"
other = "https://other.invalid"
device, project, session, wrong = [str(uuid.uuid4()) for _ in range(4)]
with tempfile.TemporaryDirectory() as tmp, patch.dict(os.environ, {"APPDATA": tmp}), \
        patch.object(consent, "broker") as broker, patch.object(consent, "initiate") as authorize, \
        patch.object(consent.Device, "post") as send:
    root = Path(tmp)/"repo"
    (root/".git").mkdir(parents=True)
    file = consent.product(device, False)
    assert file.is_relative_to(Path(tmp))
    call = Mock(return_value={"ok": True})
    authorize.return_value = {"ok": False, "code": "cancelled"}
    assert consent.discover(call, address, project, str(root), None, True)["code"] == "cancelled"
    assert not file.exists()
    file.parent.mkdir(parents=True)
    data = dict(Origin=address, Native=device, Project=str(uuid.UUID(int=0)), Token="x"*43)
    file.write_bytes(win32crypt.CryptProtectData(json.dumps(data).encode(), None, None, None, None, 1))
    stamp = file.stat().st_mtime_ns
    broker.return_value = json.dumps(dict(device_id=device, session_id=session, context=dict(
        project_id=project, unified_device=True, project_scopes={"vault:manage": True}, expires_at=1)))
    for _ in range(2):
        result = consent.discover(call, address, project, str(root), device, False)
        assert result["ok"] and result["session"] == session
        assert call.call_args.args == ("hub_attach",)
        assert call.call_args.kwargs["device"] == device
    assert consent.discover(call, other, project, str(root), device, False)["code"] == "vault_device_unavailable"
    assert file.stat().st_mtime_ns == stamp
    authorize.assert_called_once()
    service = connector.Connector.__new__(connector.Connector)
    service.pairing = Path(tmp)/"empty"
    service.config = Path(tmp)/"configured"
    service.config.touch()
    service.device = consent.restore(address, device, False)
    service.project = connector.Project.select(project, root)
    service.status = Mock(return_value={"ok": True})
    service.exchange = Mock()
    args = dict(origin=address, project=project, root=str(root), device=device, separate=False)
    for field, mismatch in [("origin", other), ("device", wrong), ("project", wrong), ("separate", True)]:
        assert not service.attach("hub_attach", {**args, field: mismatch})["ok"]
    service.exchange.assert_not_called()
    assert service.attach("hub_attach", args)["ok"]
    service.exchange.assert_called_once()
    selected = root / "selected"
    selected.mkdir()
    scope = read_scope.describe(service.device, service.project, selected, session)
    request = Mock(file="selected/note.md", action="read", prompt="fixture")
    with patch.object(read_scope.edits, "target", return_value=selected/"note.md") as resolve:
        assert not read_scope.matches(scope, service.device, service.project, request, wrong)
        request.validate.assert_not_called()
        assert read_scope.matches(scope, service.device, service.project, request, session)
        selected.rename(root/"old")
        selected.mkdir()
        assert not read_scope.matches(scope, service.device, service.project, request, session)
        resolve.assert_called_once()
    print("legacy scoped read: wrong session and replaced directory refused before path resolution")
    root.rename(Path(tmp)/"previous")
    (root/".git").mkdir(parents=True)
    assert not service.attach("hub_attach", args)["ok"]
    service.exchange.assert_called_once()
    send.assert_not_called()
print("legacy cancellation, reuse twice, mismatched origin/device/project/profile and replaced root denied")
