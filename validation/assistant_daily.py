"""Run the pinned Assistant tests with disposable homes and injected transports."""
from pathlib import Path
import os
import runpy
import subprocess
import sys
import tempfile

migration = runpy.run_path(str(Path(__file__).with_name("migration.py")))
git = migration["git"]


def check(repo, variant, rev):
    with tempfile.TemporaryDirectory(prefix="witchup-daily-") as work:
        root = Path(work)
        for name in git(repo, "ls-tree", "--name-only", rev).decode().splitlines():
            if name.endswith(".ts") or name in ("package.json", "win32-x64.json"):
                (root / name).write_bytes(git(repo, "show", rev + ":" + name))
        home = root / "empty"
        home.mkdir()
        env = {k: os.environ[k] for k in ("SystemRoot", "PATH", "ComSpec", "PATHEXT", "ProgramFiles")}
        env.update(WITCHUP_ASSISTANT_HOME=str(home), TEMP=work, TMP=work, USERPROFILE=str(home),
                   APPDATA=str(home), LOCALAPPDATA=str(home))
        # Leave the legacy runtime absent. This checks only the refusal path.
        subprocess.run(["node", "--input-type=module", "-e", """
            import assert from 'node:assert/strict';
            import {pair} from './connect.ts';
            import {doctor} from './runtime.ts';
            assert.equal(doctor().available,false);
            assert.equal(doctor().reason,'missing');
            assert.throws(()=>pair('https://example.invalid','11111111-1111-4111-8111-111111111111'),/install_required/);
        """], cwd=root, env=env, check=True)
        assert not (home / "assistant.dpapi").exists()
        print(variant, rev, "missing runtime refused without binding", flush=True)
        # Replace only the three imported transports in the temporary copy.
        # The real legacy gate and readback logic run without any external calls.
        delivery = (root / "delivery.ts").read_text(encoding="utf-8").splitlines()
        assert delivery[:3] == ["import {execFileSync} from 'node:child_process'",
                                "import {git} from './development.ts'", "import {witch} from './dispatch.ts'"]
        (root / "delivery_fixture.ts").write_text(
            "const {execFileSync,git,witch} = globalThis.fixture\n" + "\n".join(delivery[3:]), encoding="utf-8")
        # Redirect only legacy worktree storage and ls-remote transport.
        development = (root / "development.ts").read_text(encoding="utf-8")
        mount = "'F:/codex/worktrees'"
        remote = "'ls-remote','--exit-code','origin'"
        assert development.count(mount) == int(variant == "internal") and development.count(remote) == 1
        (root / "development_fixture.ts").write_text(
            development.replace(mount, "realpathSync.native(process.cwd()),'worktrees'")
                       .replace(remote, "'ls-remote','--exit-code','.'"), encoding="utf-8")
        # Pair only inside the empty home. Stub installation status and model
        # readiness, keeping the legacy DPAPI and lease lifecycle intact.
        pair = (root / "connect.ts").read_text(encoding="utf-8")
        doctor = "import {home,doctor} from './runtime.ts'"
        provider = "import {configuredModel,configure} from './providers.ts'"
        assert pair.count(doctor) == pair.count(provider) == 1
        pair = pair.replace(doctor, "import {home} from './runtime.ts'\nconst doctor=()=>({available:true})")
        pair = pair.replace(provider, "import {configure} from './providers.ts'\nconst configuredModel=()=>({health:async()=>({ready:false,model:null})})")
        (root / "connect_fixture.ts").write_text(pair, encoding="utf-8")
        for script in ("connection_parity.mjs", "provider_parity.mjs", "development_parity.mjs", "assistant_boundaries.mjs", "followup.mjs", "delivery_parity.mjs"):
            subprocess.run(["node", "--input-type=module", "-e",
                            Path(__file__).with_name(script).read_text(encoding="utf8")],
                           cwd=root, env={**env, "FIXTURE_VARIANT": variant}, check=True, timeout=30)
        for suite in ("hub", "dispatch", "schedule", "ledger", "development", "recovery",
                      "delivery", "analysis", "observe", "providers", "local", "worker"):
            result = subprocess.run(["node", "--test", "--test-reporter=tap", suite+".test.ts"],
                                    cwd=root, env=env, capture_output=True, timeout=60)
            lines = result.stdout.decode("utf8", errors="replace").splitlines()
            if result.returncode:
                raise RuntimeError((variant, suite, [s for s in lines if s.strip().startswith(("not ok", "error:", "code:", "Error:"))]))
            counts = {s.split()[1]:int(s.split()[2]) for s in lines
                      if s.startswith(("# pass ", "# fail ", "# skipped "))}
            assert counts["pass"] and not counts["fail"]
            # Never opt into paid or machine-local inference in this fixture.
            assert counts["skipped"] == int(suite in {"local", "providers"}), (suite, counts)
            print(variant, suite, counts, flush=True)


if __name__ == "__main__":
    check(sys.argv[1], "public", migration["PUBLIC"])
    check(sys.argv[2], "internal", migration["INTERNAL"])
