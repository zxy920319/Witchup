"""T-V67. Legacy sync wrapper with a pinned CLI and disposable profile."""
import hashlib
import os
from pathlib import Path
import shutil
import sys
import tempfile
from unittest.mock import patch

sys.path.insert(0, str(Path(sys.argv[1]).resolve()))
from witchup_vault.skill import sync_skill

if not __debug__:
    raise RuntimeError("fixture requires checks")
source = Path.home()/".local/bin/witchup.exe"
with tempfile.TemporaryDirectory() as folder:
    home = Path(folder).resolve()
    cli = home/".local/bin/witchup.exe"
    cli.parent.mkdir(parents=True)
    shutil.copyfile(source, cli)
    assert hashlib.sha256(cli.read_bytes()).hexdigest() == "3bee0bff973ec86a913893c09918433b0b36c3ef551cc7aefcb1a02073633902"
    result = home/".agents/skills/witchup/SKILL.md"
    env = {k: str(home) for k in ("USERPROFILE", "APPDATA", "HOME", "LOCALAPPDATA", "TEMP", "TMP")}
    env["SystemRoot"] = os.environ["SystemRoot"]
    with patch.dict(os.environ, env, clear=True):
        assert Path.home() == home
        assert sync_skill()[0]
        installed = result.read_bytes()
        assert installed and sync_skill()[0] and result.read_bytes() == installed
        result.write_bytes(b"local edit")
        success, message = sync_skill()
        assert not success and "保留" in message and result.read_bytes() == b"local edit"
print("legacy verified twice, local edit retained")
