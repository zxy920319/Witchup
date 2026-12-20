"""Static legacy settings from generated values. Never run a configured command."""
from pathlib import Path
import sys
import tempfile
from types import SimpleNamespace
from unittest.mock import patch

sys.path.insert(0, str(Path(sys.argv[1]).resolve()))
from witchup_vault import inventory, skill

with tempfile.TemporaryDirectory() as tmp:
    root = Path(tmp)
    data = {"mcpServers": {"sample": {
        "enabled": True, "disabled": True, "command": "never-run",
        "args": ["pkg@latest", "--token", "C:/"], "apiKey": "private-marker",
    }, "sk-test-token": {"url": "private-marker"}}, "plugins": {"local": False},
            "approval_policy": "never"}
    probe = inventory.Inventory(root)
    with patch("subprocess.Popen", side_effect=AssertionError("unexpected execution")):
        probe.servers(data, "fixture", root/"sample.json", "project", "test")
    flags = set(probe.items[0].flags)
    assert flags == {"开关冲突", "浮动版本", "核对宽泛路径", "疑似明文凭据", "核对凭据参数"}
    assert "private-marker" not in repr(probe.items)
    assert "never-run" not in repr(probe.items)
    original = root/"skills"/"kept"
    original.mkdir(parents=True)
    (original/"SKILL.md").write_text("v1")
    previous = inventory.digest(original)
    (original/"SKILL.md").write_text("v2")
    assert inventory.digest(original) != previous
    print("legacy risk flags=5, private values withheld, changed skill detected")

for status in (0, 0, 1):
    output = SimpleNamespace(returncode=status, stdout=b"witchup sync complete\n" if not status else b"",
                             stderr=b"unmanaged or modified Skill preserved" if status else b"")
    with patch.object(skill.subprocess, "run", return_value=output) as mock:
        ok, _ = skill.sync_skill()
        assert ok == (status == 0) and mock.call_args.args[0][1:] == ["skill","sync"]
print("legacy sync decisions (stub) accepted twice, modified conflict preserved")
