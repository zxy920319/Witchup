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

# Only manual project inputs. Never call discover() or consult a real session index.
import json
from witchup_vault import agent_ui

with tempfile.TemporaryDirectory() as tmp:
    home = Path(tmp)
    config = home / "fixture.json"
    config.write_text(json.dumps({"mcpServers":{"testing":{"enabled":True,"disabled":True}},
                                  "plugins":{"local":False}}))

    def observe(project, names, rev):
        root = home / project
        for name in names:
            folder = root / "skills" / name
            folder.mkdir(parents=True, exist_ok=True)
            (folder/"SKILL.md").write_text(name + str(rev))
        scan = inventory.Inventory(home)
        scan.agents["fixture"] = home
        scan.project(str(root), "fixture", "手动添加")
        scan.projects[root]["available"] = True
        scan.skills("fixture", root/"skills", "项目级", str(root))
        scan.read("fixture", config, "用户级")
        scan.compare()
        tabs = {name:agent_ui.view(scan, name)[1] for name in agent_ui.TABS}
        assert list(tabs) == ["Agent","项目","Skills","MCP","插件","安装明细","重复与风险","扫描说明"]
        assert [len(tabs[k]) for k in agent_ui.TABS] == [2,1,2,1,1,4,1,5]
        assert "开关冲突" in repr(tabs["重复与风险"])
        assert "local" in repr(tabs["插件"]) and "testing" in repr(tabs["MCP"])
        assert all(name in repr(tabs["Skills"]) for name in names)
        return {r.name:r.digest for r in scan.items if r.kind=="Skill"}

    first = observe("A", ["kept","removed"], 1)
    other = observe("B", ["other","project"], 1)
    (home/"A"/"skills"/"removed"/"SKILL.md").unlink()
    current = observe("A", ["kept","added"], 2)
    assert current.keys() - first.keys() == {"added"}
    assert first.keys() - current.keys() == {"removed"}
    assert current["kept"] != first["kept"]
    assert other.keys().isdisjoint(current)
    print("legacy A/B/A manual scope, eight views, added/removed/changed 1/1/1")

# Authorized project fixtures only. Same folder repeated, distinct roots with same basename.
with tempfile.TemporaryDirectory() as tmp:
    home = Path(tmp)
    roots = [home / side / "demo" for side in ("first", "second")]
    for folder in roots:
        folder.mkdir(parents=True)
    data = {"mcpServers":{"testing":{"enabled":True}}, "mcp":{"testing":{"enabled":True}}}
    probe = inventory.Inventory(home)
    with patch.object(probe, "config", side_effect=AssertionError("unexpected discovery")), \
         patch.object(probe, "codex", side_effect=AssertionError("unexpected session access")), \
         patch("subprocess.Popen", side_effect=AssertionError("unexpected execution")):
        for folder in (roots[0], roots[0], roots[1]):
            probe.project(str(folder), "fixture", "手动添加")
        assert set(probe.projects) == set(roots)
        assert all(not row["count"] for row in probe.projects.values())
        probe.servers(data, "fixture", home/"manual.json", "project", "test")
        assert [row.name for row in probe.items] == ["testing"]
    print("legacy repeated scope deduplicated, same basename separate, one MCP, no discovery")
