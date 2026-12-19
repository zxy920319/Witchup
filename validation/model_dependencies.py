"""T-V38 legacy fixture. Only synthetic workflow and model names."""
import json
from pathlib import Path
import sys
import tempfile

sys.path.insert(0, str(Path(sys.argv[1]).resolve()))
from witchup_vault import Studio, models

with tempfile.TemporaryDirectory(prefix="v38-") as tmp:
    root = Path(tmp)
    for folder in ["a", "b"]:
        (root / folder).mkdir()
        (root / folder / "demo.gguf").write_bytes(b"synthetic")
    inputs = {
        "1": {"class_type": "Loader", "inputs": {"model": "a/demo.gguf"}},
        "2": {"class_type": "Sampler", "inputs": {"source": ["1", 0]}},
        "3": {"class_type": "Decoder", "inputs": {"model": "missing.pt"}},
    }
    (root / "valid.json").write_text(json.dumps(inputs))
    (root / "invalid.json").write_text("{")
    items = Studio.inventory([root], [], deep=False)["items"]
    count, evidence, unmatched, errors = models.graph_info([root], items)
    assert count == 1 and len(errors) == 1 and len(evidence) == 2
    assert unmatched == {("valid.json", "Decoder", "missing.pt")}
    for lines in evidence.values():
        assert any("#1 Loader" in line and "Sampler" in line and "同名多路径" in line for line in lines)
    print("legacy graphs=1 damaged=1 ambiguous_paths=2 missing=1 downstream=Sampler")
