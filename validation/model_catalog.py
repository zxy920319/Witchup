"""T-V39/40. Legacy reads generated headers only, no user catalog or model."""
import sys
import json
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(sys.argv[1]).resolve()))
from witchup_vault import models

a = "demo-v1.2-fp16.safetensors"
b = "demo-v1.2-fp8.safetensors"
assert models.identity(a) == ("demo-@", (1, 2), "fp16")
assert models.identity(b)[2] == "fp8"
item = dict(alternative="Demo v2", note="candidate", source="https://huggingface.co/example/demo")
active = models.check_catalog({a: item})
assert active[a] == item and b not in active
for bad in [{}, {a: item, b: dict(item, note="")}, {a: dict(item, source="http://example.org")}]:
    try:
        active = models.check_catalog(bad)
    except ValueError:
        assert active == {a: item}
        continue
    raise AssertionError("invalid catalog accepted")
with tempfile.TemporaryDirectory() as root:
    path = Path(root) / a
    header = json.dumps({"weight": {"dtype": "BF16", "shape": [2], "data_offsets": [0,4]}}).encode()
    path.write_bytes(len(header).to_bytes(8, "little") + header + bytes(4))
    assert "BF16" in models.metadata(path)
print("legacy distinct precision, BF16 header vs fp16 name, catalog 1 valid / 3 invalid")

# T-V41 uses a fake transport. No publisher request leaves the test.
from unittest.mock import patch

calls = []
class Provider:
    status = 200

    def __init__(self, host, timeout):
        assert host == "huggingface.co" and timeout == 6

    def request(self, method, route):
        assert method == "GET" and route.endswith("&sort=createdAt&direction=-1&limit=80")
        self.org = route.split("author=")[1].split("&")[0]
        calls.append(self.org)

    def getresponse(self):
        if self.org == "Qwen":
            raise OSError("offline")
        return self

    def read(self, limit):
        assert limit == 4 * 1024**2
        return json.dumps([{"id": self.org + "/demo", "createdAt": "2026-01-02T00:00:00Z"}, {"id": "other/demo"}]).encode()

    def close(self):
        pass

with patch("http.client.HTTPSConnection", Provider):
    fresh, errors = models.update_sources()
assert tuple(calls) == models.PUBLISHERS and errors == ["Qwen"]
assert len(fresh) == 4 and all(len(entries) == 1 for entries in fresh.values())
print("legacy publishers=5 valid=4 offline=1 limit=80")

# Replay only the online cache branch from the old scan, with no disk or network access.
import ast
from types import SimpleNamespace
core = Path(sys.argv[1]) / "witchup_vault" / "core.py"
branches = [n for n in ast.walk(ast.parse(core.read_text(encoding="utf-8-sig")))
            if isinstance(n, ast.If) and ast.unparse(n.test) == "opts.get('online')"
            and "models.update_sources()" in ast.unparse(n)]
assert len(branches) == 1
refresh = compile(ast.Module(branches, type_ignores=[]), str(core), "exec")
cache = {"stamp": 0}
calls.clear()
with patch("http.client.HTTPSConnection", Provider):
    for now, expected in [(100, 5), (86499, 5), (86500, 10), (86504, 15)]:
        if now == 100:
            cache["stamp"] = -86400
        with patch.object(Provider, "status", 503 if now == 86500 else 200):
            exec(refresh, dict(opts={"online": True}, models=models,
                               time=SimpleNamespace(time=lambda: now),
                               status=lambda _: None, load=lambda *_: cache,
                               save=lambda _, data: cache.update(data)))
        assert len(calls) == expected
        assert cache["sources"] == fresh
        assert cache["stamp"] == (86504 if now == 86504 else 100)
        assert cache["errors"] == (list(models.PUBLISHERS) if now == 86500 else ["Qwen"])
print("legacy cache 86399/86400, offline and recovery passed")
