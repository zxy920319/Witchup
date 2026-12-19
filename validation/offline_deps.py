"""Generate tiny local packages, never install into the user's environment."""
import base64, hashlib, io, json, os, subprocess, sys, tarfile, zipfile
from pathlib import Path

root = Path.cwd()
assert root.name.startswith("probe057-")
tool, exe, state, mode = sys.argv[1:]
assert mode in {'copy', 'hardlink', 'reuse'}
exe, state = Path(exe), Path(state)
assert exe.is_absolute() and exe.name.lower() == tool + ".exe"
assert tool in {"pnpm", "uv"} and state.is_dir()
env = {k:os.environ[k] for k in ("SystemRoot", "windir", "COMSPEC") if k in os.environ}
env.update({k:str(state) for k in ("USERPROFILE","HOME","APPDATA","LOCALAPPDATA","TEMP","TMP","PNPM_HOME")})
env.update(PATH=str(Path(sys.executable).parent), UV_OFFLINE="1", UV_NO_CONFIG="1",
           UV_PYTHON_DOWNLOADS="never", UV_CACHE_DIR=str(state/"cache"),
           npm_config_ignore_scripts="true", npm_config_offline="true",
           npm_config_manage_package_manager_versions="false", CI="1")
def run(*args):
    subprocess.run([exe,*args],env=env,check=True,timeout=60)

if mode=="reuse":
    # The caller supplies only the disposable migrated store and generated
    # package/lock inputs. Keep home and installer scratch outside the store.
    assert state.is_absolute() and root.drive != state.drive
    env.update({k:str(root) for k in ("USERPROFILE","HOME","APPDATA","LOCALAPPDATA","TEMP","TMP","PNPM_HOME")})
    if tool=="uv":
        env["UV_CACHE_DIR"]=str(state)
        run("sync","--offline","--frozen","--no-install-project","--no-build","--link-mode","copy","--python",sys.executable)
    else:
        run("install","--offline","--ignore-scripts","--store-dir",str(state),
            "--package-import-method=copy","--config.node-linker=hoisted","--frozen-lockfile")
    sys.exit(0)

if tool=="uv":
    filename="demo_pkg-1.0-py3-none-any.whl"
    meta="demo_pkg-1.0.dist-info/"
    with zipfile.ZipFile(filename,"w") as archive:
        rows = []
        for name,value in {
            "demo_pkg.py": "answer=42\n",
            meta+"METADATA": "Metadata-Version: 2.1\nName: demo-pkg\nVersion: 1.0\n\n",
            meta+"WHEEL": "Wheel-Version: 1.0\nGenerator: fixture\nRoot-Is-Purelib: true\nTag: py3-none-any\n",
        }.items():
            archive.writestr(name,value)
            digest=base64.urlsafe_b64encode(hashlib.sha256(value.encode()).digest()).decode().rstrip("=")
            rows.append(f"{name},sha256={digest},{len(value)}\n")
        archive.writestr(meta+"RECORD","".join(rows)+meta+"RECORD,,\n")
    Path("pyproject.toml").write_text('[project]\nname="probe"\nversion="1.0"\nrequires-python=">=3.12"\ndependencies=["demo-pkg"]\n[tool.uv.sources]\ndemo-pkg={path="'+filename+'"}\n')
    run("lock","--offline","--python",sys.executable)
    run("sync","--offline","--frozen","--no-install-project","--no-build","--link-mode",mode,"--python",sys.executable)
else:
    with tarfile.open("fixture.tgz","w:gz") as archive:
        for name,value in {"package.json":b'{"name":"demo-pkg","version":"1.0.0"}',
                           "index.js":b"module.exports=42"}.items():
            info=tarfile.TarInfo("package/"+name)
            info.size=len(value)
            archive.addfile(info,io.BytesIO(value))
    Path("package.json").write_text(json.dumps({"name":"probe","version":"1.0.0","private":True,
                                               "dependencies":{"demo-pkg":"file:fixture.tgz"}}))
    flags=["install","--offline","--ignore-scripts","--store-dir",str(state/"store"),
           "--package-import-method="+mode,"--config.node-linker=hoisted"]
    run(*flags,"--lockfile-only","--no-frozen-lockfile")
    run(*flags,"--frozen-lockfile")
