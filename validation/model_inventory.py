"""T-V37. Generated roots only. Run legacy first and rebuild before Desktop."""
import json
from pathlib import Path
import subprocess
import sys
import tempfile

BASE = Path(__file__).resolve().parents[1]
M = 1024**2
CASES = {
    "weights/Alpha-v1.2-Q4_K_M.gguf": 15,
    "weights/Alpha-v1.2-FP16.safetensors": 16,
    "weights/Alpha-v1.2-BF16.PT": 17,
    "other/untagged.onnx": 18,
    "weights/legacy.pth": 19,
    "other/unknown.zzz": 20,
    "other/blob.bin": 10*M,
    "other/small.bin": 10*M-1,
    "models--org--name/blobs/item": M+1,
    "models--org--name/blobs/tiny": M,
    "other/old.ggml": 21,
    "other/latest.sft": 22,
    "other/test.ckpt": 23,
    "other/inflight.part": 24,
    "other/pause.gguf.witchup-vault-disabled": 25,
    "other/pause.pth.disksense-disabled": 26,
}

def fixture(root):
    for name, length in CASES.items():
        p = root / name
        p.parent.mkdir(exist_ok=True, parents=True)
        with p.open("xb") as f:
            f.truncate(length)

def check(parent):
    from witchup_vault import Studio, models
    with tempfile.TemporaryDirectory(prefix="v37-old-", dir=parent) as tmp:
        root = Path(tmp)
        fixture(root)
        data = Studio.inventory([root, root / "weights", root], [], deep=False)
        # The legacy response echoes input roots even though the walk deduplicates them.
        assert len(data["roots"]) == 3 and not data["bad"] and not data["skip"]
        expected = sorted([str(Path(r["path"]).relative_to(root)), r["size"],
                           models.identity(r["name"])[2]] for r in data["items"])
        assert len(expected) == len({x[0] for x in expected}) == 13
        print("legacy", root.drive, len(expected), sorted(set(x[2] for x in expected)))
        import ast
        from types import SimpleNamespace
        from unittest.mock import Mock, patch
        from witchup_vault import core
        app = ast.parse((Path(sys.argv[1]) / "witchup_vault/app.py").read_bytes())
        method, = (m for m in ast.walk(app) if isinstance(m, ast.FunctionDef) and m.name == "benchmark")
        ns = dict(load=core.load, save=core.save, simpledialog=Mock())
        exec(compile(ast.Module([method], []), "old benchmark", "exec"), ns)
        records = {"weights/Alpha-v1.2-FP16.safetensors":"4 GiB / 3 s", "weights/Alpha-v1.2-BF16.PT":"6 GiB / 5 s"}
        with patch.object(core,"DATA",root/"state"):
            for name, note in records.items():
                selected = [None,None,str(root / name),{"analysis":""}]
                ns["simpledialog"].askstring.return_value = note
                ns["benchmark"](SimpleNamespace(selected=Mock(return_value=selected),page=0,show=Mock()))
                assert note in selected[3]["analysis"]
            subprocess.run([sys.executable,"-I","-B","-c", """
import sys,json
from pathlib import Path
sys.path.insert(0,sys.argv[1])
from witchup_vault import core
root = Path(sys.argv[2])
core.DATA = root/"state"
assert core.load("bench.json", {}) == {str(root/name): v for name,v in json.loads(sys.argv[3]).items()}
""", str(Path(sys.argv[1]).resolve()), str(root), json.dumps(records)], check=True)
            print("legacy benchmark 2 reloaded by separate process")
    if "--legacy" in sys.argv:
        return
    with tempfile.TemporaryDirectory(prefix="v37-new-", dir=parent) as tmp:
        root = Path(tmp)
        fixture(root)
        exe = BASE / "target/debug/examples/model_inventory.exe"
        result = json.loads(subprocess.check_output([exe], cwd=root))
        assert sorted(result) == expected
        print("desktop", root.drive, len(result), "matched")

def paired(parents):
    from witchup_vault import Studio, models
    def populate(roots):
        for root in roots:
            fixture(root)
            for name in ("a","b"):
                (root/name).mkdir()
                (root/name/"demo.gguf").write_bytes(b"synthetic")
    with tempfile.TemporaryDirectory(dir=parents[0]) as a, tempfile.TemporaryDirectory(dir=parents[1]) as b:
        roots = [Path(a), Path(b)]
        populate(roots)
        data = Studio.inventory([*roots, roots[0], roots[0]/"weights"], [], deep=False)
        expected = sorted([index,str(Path(r["path"]).relative_to(root)),r["size"],models.identity(r["name"])[2]]
            for index,root in enumerate(roots) for r in data["items"] if Path(r["path"]).is_relative_to(root))
        assert len(expected) == len(data["items"]) == 30
    with tempfile.TemporaryDirectory(prefix="v37-new-",dir=parents[0]) as a, tempfile.TemporaryDirectory(prefix="v37-new-",dir=parents[1]) as b:
        populate([Path(a),Path(b)])
        exe=BASE / "target/debug/examples/model_inventory.exe"
        result=json.loads(subprocess.check_output([exe,"--pair",b],cwd=a))
        assert sorted(result)==expected
        print("paired inventory: 30 paths, lengths and precisions; two workflow ambiguities, missing, downstream, damaged OK")


if __name__ == "__main__":
    sys.path.insert(0, str(Path(sys.argv[1]).resolve()))
    parents = [Path(tempfile.gettempdir()), BASE / "target"]
    assert parents[0].drive.lower() != parents[1].drive.lower()
    for parent in parents:
        check(parent)
    if "--legacy" not in sys.argv:
        paired(parents)
