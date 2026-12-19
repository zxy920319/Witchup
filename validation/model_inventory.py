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
    if "--legacy" in sys.argv:
        return
    with tempfile.TemporaryDirectory(prefix="v37-new-", dir=parent) as tmp:
        root = Path(tmp)
        fixture(root)
        exe = BASE / "target/debug/examples/model_inventory.exe"
        result = json.loads(subprocess.check_output([exe], cwd=root))
        assert sorted(result) == expected
        print("desktop", root.drive, len(result), "matched")

if __name__ == "__main__":
    sys.path.insert(0, str(Path(sys.argv[1]).resolve()))
    parents = [Path(tempfile.gettempdir()), BASE / "target"]
    assert parents[0].drive.lower() != parents[1].drive.lower()
    for parent in parents:
        check(parent)
