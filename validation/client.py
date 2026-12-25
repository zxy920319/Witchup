"""Windows-only integration checks for the exact independent Client pinned by Desktop."""
import hashlib
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile


def main():
    if os.name != "nt" or not __debug__:
        raise RuntimeError("Run on Windows without Python optimization")
    repo = Path(__file__).resolve().parents[1]
    bridge = (repo / "desktop/core/src/tools/bridge.rs").read_text(encoding="utf-8")
    pin, = re.findall(r'pub const CLIENT_SHA256: &str = "([a-f0-9]{64})";', bridge)
    source = Path.home() / ".local/bin/wumode.exe"
    system = Path(os.environ["SystemRoot"])
    with tempfile.TemporaryDirectory(prefix="Client 演练 ") as scratch:
        home = Path(scratch)
        client = home / ".local/bin/wumode.exe"
        client.parent.mkdir(parents=True)
        shutil.copyfile(source, client)
        if hashlib.sha256(client.read_bytes()).hexdigest() != pin:
            raise RuntimeError("Client differs from the native bridge pin")
        # No inherited session, profile, credentials, proxy or launcher path.
        env = dict(SystemRoot=str(system), PATH=str(system / "System32"),
                   USERPROFILE=scratch, HOME=scratch, TEMP=scratch, TMP=scratch,
                   APPDATA=str(home / "roaming"), LOCALAPPDATA=str(home / "local"),
                   CODEX_HOME=str(home / ".codex"))

        def run(*args, success):
            result = subprocess.run([client, *args], env=env, cwd=home, timeout=15,
                                    capture_output=True, stdin=subprocess.DEVNULL)
            assert (result.returncode == 0) == success, (args[0], result.returncode)
            return result

        skill = home / ".agents/skills/wumode/SKILL.md"
        run("skill", "sync", success=True)
        if not skill.is_file():
            skill = home / ".agents/skills/witchup/SKILL.md"
        original = skill.read_bytes()
        assert original and (b"wumode" in original or b"witchup" in original)
        installation = (repo / "desktop/core/src/tools/bridge/installation.rs").read_text(encoding="utf-8")
        expected, = re.findall(r'const EMBEDDED_SKILL: &str =\s*"([a-f0-9]{64})";', installation)
        assert hashlib.sha256(original).hexdigest() == expected
        run("skill", "sync", success=True)
        assert skill.read_bytes() == original
        edited = original + b"\nlocal user notes\n"
        skill.write_bytes(edited)
        refused = run("skill", "sync", success=False)
        assert b"unmanaged or modified Skill preserved" in refused.stderr
        assert skill.read_bytes() == edited
        print("PASS pinned Client sync, repeat sync and preservation of local edits")
        for token in ("bad", "0" * 64):
            denied = run("open-uri", "wumode-core://resume/" + token, success=False)
            denied_legacy = run("open-uri", "witchup-core://resume/" + token, success=False)
            assert b"resume unavailable" in denied_legacy.stderr
            assert b"resume unavailable" in denied.stderr
        assert not (home / ".codex").exists()
        assert skill.read_bytes() == edited
        print("PASS malformed and unavailable resume actions rejected in empty profile")


if __name__ == "__main__":
    main()
