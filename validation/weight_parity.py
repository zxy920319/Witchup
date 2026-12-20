"""Legacy model lifecycle in a reset, disposable directory. No real downloads."""
import hashlib
import io
import json
from pathlib import Path
import sys
import tempfile
from unittest.mock import patch

sys.path.insert(0, str(Path(sys.argv[1]).resolve()))
from witchup_vault import Review, ops, services


def reject(f):
    try:
        f()
    except (ValueError, OSError):
        return
    raise AssertionError("unexpected success")


def describe(path, disabled):
    s = path.stat()
    return dict(path=str(path), size=s.st_size, disabled=disabled,
                ino=s.st_ino, mtime_ns=s.st_mtime_ns)


with tempfile.TemporaryDirectory() as state, tempfile.TemporaryDirectory() as tmp:
    ops.ROOT = Path(state)
    root = Path(tmp)
    path = root / "sample.gguf"
    payload = b"fixture-weight"
    path.write_bytes(payload)
    (root / "workflow.json").write_text('{"1":{"class_type":"Loader","inputs":{"model":"other.gguf"}}}')
    source = "https://huggingface.co/example/repo/resolve/main/sample.gguf"
    assert services.source_url(source) == source
    reject(lambda: services.source_url(source + "?token=invalid"))
    reject(lambda: services.Redirect().redirect_request(None, None, 302, "", {}, "https://example.org/file"))
    assert not Review.eligible(dict(describe(path, False), repo=True))
    paused = Review.toggle(describe(path, False))
    path.write_bytes(b"occupied")
    reject(lambda: Review.toggle(describe(paused, True)))
    assert path.read_bytes() == b"occupied"
    path.unlink()
    assert Review.toggle(describe(paused, True)) == path
    registration = {"url": source, "sha": hashlib.sha256(payload).hexdigest()}
    before = path.stat()
    assert before.st_ino
    uid = ops.hold(ops.ticket(path, "模型", registration))
    assert not path.exists()
    ops.release(uid)
    assert before.st_dev == path.stat().st_dev and before.st_ino == path.stat().st_ino
    assert path.read_bytes() == payload
    print("legacy source guard, conflict, toggle, hold and byte-exact restore passed")
    with patch.object(services.o, "sql", wraps=ops.sql) as write, patch.object(services.o, "audit"):
        path.unlink()
        item = dict(kind="模型", state="已清除", path=str(path), source=json.dumps(registration),
                    bytes=len(payload), hash=registration["sha"], id=uid)
        def interrupt(*args, **kwargs):
            raise OSError("offline")
        for fetch in [interrupt, lambda *a, **k: io.BytesIO(payload[:-1]),
                      lambda *a, **k: io.BytesIO(b"x" * len(payload))]:
            reject(lambda: services.download(item, fetch))
            assert not path.exists() and not list(root.glob("*.witchup-vault-download"))
        assert not any(c.args[0].lower().startswith("update vault") for c in write.call_args_list)
        services.download(item, lambda *a, **kw: io.BytesIO(payload))
        assert path.read_bytes() == payload
    print("legacy offline/short/wrong-hash withheld; verified recovery passed")
    previous = set()
    for when, paths in [(1, [path]), (2, [path]), (3, []), (4, [path]), (8, [path])]:
        previous = services.note_observed(paths, previous, when)
    row = ops.pref("usage", {})[services.key(path)]
    assert row == {"first": 1, "last": 8, "count": 2}
    print("legacy observed first=1 last=8 transitions=2")
