"""Run legacy dependency planning and installation on local generated files only."""
from pathlib import Path
import json
import os
import shutil
import subprocess
import sys
import tempfile
from unittest.mock import patch

sys.path.insert(0, str(Path(sys.argv[1]).resolve()))
from witchup_vault import projects, ops

if not __debug__:
    raise RuntimeError("fixture requires checks")
fixture = Path(__file__).with_name("offline_deps.py").resolve()
with tempfile.TemporaryDirectory(prefix="probe057-") as tmp:
    base = Path(tmp).resolve()
    home = base/"profile"
    home.mkdir()
    ops.ROOT = base/"audit"
    env = {k: os.environ[k] for k in ("SystemRoot", "COMSPEC", "WINDIR")}
    env.update({k: str(home) for k in ("HOME", "USERPROFILE", "APPDATA", "LOCALAPPDATA",
                                      "TEMP", "TMP", "PNPM_HOME")})
    env.update(PATH=str(projects.NODE.parent), UV_OFFLINE="1", UV_NO_CONFIG="1",
               UV_PYTHON=sys.executable, UV_PYTHON_DOWNLOADS="never",
               npm_config_ignore_scripts="true", npm_config_offline="true",
               npm_config_manage_package_manager_versions="false", CI="1")
    with patch.object(projects, "store_root", return_value=base/"store"), \
            patch.dict(os.environ, env, clear=True):
        for tool, manifest, lock, folder, module in [
            ("uv", "pyproject.toml", "uv.lock", ".venv", "Lib/site-packages/demo_pkg.py"),
            ("pnpm", "package.json", "pnpm-lock.yaml", "node_modules", "demo-pkg/index.js")
        ]:
            seed = base/("probe057-" + tool)
            seed.mkdir()
            state = base/(tool+"-seed")
            state.mkdir()
            exe = Path(sys.argv[2 if tool == "uv" else 3])
            subprocess.run([sys.executable, "-I", fixture, tool, exe, state, "copy"],
                           cwd=seed, env=env, check=True, timeout=90)
            dest = base/("checkout-"+tool)
            dest.mkdir()
            for item in (manifest, lock, "fixture.tgz" if tool=="pnpm" else "demo_pkg-1.0-py3-none-any.whl"):
                shutil.copyfile(seed/item, dest/item)
            expected = (seed/lock).read_bytes()
            plan = projects.deps(dest, tool)
            assert "--frozen" in plan and str(base/"store"/tool) in plan
            assert not (dest/folder).exists()
            projects.deps(dest, tool, True)
            assert (dest/lock).read_bytes() == expected
            assert (dest/folder/module).read_bytes() == (seed/folder/module).read_bytes()
            try:
                projects.deps(dest, tool, True)
            except ValueError as exc:
                assert "保留" in str(exc)
            else:
                raise AssertionError("existing environment not protected")
            assert (dest/lock).read_bytes() == expected
            print(tool, "frozen offline install identical; occupied target rejected")
        checkout = base/"import"
        checkout.mkdir()
        (checkout/"package.json").write_text(json.dumps(dict(name="fixture", version="1.0.0", private=True)))
        npm = checkout/"package-lock.json"
        npm.write_text(json.dumps(dict(name="fixture", version="1.0.0", lockfileVersion=3,
                                       packages={"":{"name":"fixture","version":"1.0.0"}})))
        before = npm.read_bytes()
        assert "import" in projects.deps(checkout, "pnpm")
        projects.deps(checkout, "pnpm", True)
        assert npm.read_bytes() == before and (checkout/"pnpm-lock.yaml").is_file()
        print("legacy offline npm to pnpm import, original lock retained")
