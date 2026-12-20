"""T-H13. Exercise the legacy confirmation on an isolated, synthetic pairing."""
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(sys.argv[1]).resolve()))
from witchup_vault.collaboration import Collaboration, messagebox

with TemporaryDirectory() as temp:
    c = Collaboration.__new__(Collaboration)
    c.window = c.service = None
    c.device = device = Mock()
    device._token = object()
    c.audit = Mock(path=Path(temp) / "placeholder")
    c.pairing.touch()
    c.policy = policy = Mock(enabled=True, grants={"test": True}, pending={"one": True})
    c.stop = Mock()
    with patch.object(messagebox, "askyesno", side_effect=[False, True]):
        c.confirm_disconnect()
        assert c.pairing.exists() and device._token is not None and policy.enabled
        c.stop.assert_not_called()
        policy.revoke.assert_not_called()
        policy.decide.assert_not_called()
        c.confirm_disconnect()
    assert c.device is None and device._token is None and c.policy is None
    assert not c.pairing.exists() and not policy.enabled and c.status == "未连接"
    policy.revoke.assert_called_once_with("test")
    policy.decide.assert_called_once_with("one", None)
    c.stop.assert_called_once()
print("legacy cancel retained; confirm revoked, refused pending, stopped, forgot")
