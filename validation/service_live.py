"""Run legacy authenticated pipe, writer lock and cancellation with disposable state."""
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import time
from unittest.mock import patch

sys.path.insert(0, str(Path(sys.argv[1]).resolve()))
from witchup_vault import background as old, catalog


def configure(root):
    data = root / "state"
    old.DATA = old.core.DATA = catalog.DATA = data
    old.ENDPOINT = data / "endpoint.json"
    old.PIPE = r"\\.\pipe\witchup-fixture-" + root.name


def limited_scan(opts, status, stop, listing):
    # Hold the real catalog at the first directory until the pipe receives cancel.
    with listing(opts["disks"][0]) as entries:
        assert len(list(entries)) == 256
    status("listed")
    until = time.monotonic() + 15
    while not stop() and time.monotonic() < until:
        time.sleep(.01)
    assert stop()
    raise InterruptedError


def wait(action, predicate, **kwargs):
    for _ in range(250):
        reply = old.call(action, **kwargs)
        if predicate(reply):
            return reply
        time.sleep(.04)
    raise AssertionError((action, reply["code"], reply.get("job", {}).get("state")))


def run(root):
    configure(root)
    files = root / "files"
    files.mkdir()
    for i in range(256):
        (files / str(i)).write_bytes(b"fixture")
    assert old.call("health")["code"] == "offline"
    old.core.save("last-good.json", dict(now=500, disks=[], files=[], growth=[], model={},
                                         scan_id="good", dupes=[], apps=[], jobs=[]))
    cmd = [sys.executable, "-B", "-I", __file__, sys.argv[1], str(root)]
    previous = None
    for cycle in range(2):
        proc = subprocess.Popen(cmd)
        try:
            health = wait("health", lambda r: r["ok"])
            assert proc.poll() is None and not health["running"]
            assert health["pid"] == int((root / "writer.pid").read_text())
            assert {"job", "cancel", "snapshot"} <= set(health["actions"])
            endpoint = json.loads(old.ENDPOINT.read_text(encoding="utf8"))
            if previous:
                assert previous["address"] != endpoint["address"]
                with patch.object(old.core, "load", return_value=previous):
                    assert old.call("health")["code"] == "offline"
                assert old.call("job", id="5")["job"]["state"] == "cancelled"
            else:
                subprocess.run(cmd, check=True, timeout=10)
                assert old.call("health")["pid"] == health["pid"]
                assert old.call("scan", id="5", roots=[str(files)])["ok"]
                wait("job", lambda r: r["job"].get("message") == "listed", id="5")
                assert old.call("status")["running"] == ["5"]
                assert old.call("stop")["code"] == "busy"
                assert old.call("cancel", id="6")["code"] == "unknown_job"
                assert old.call("cancel", id="5")["ok"]
                wait("job", lambda r: r["job"]["state"] == "cancelled", id="5")
            previous = endpoint
            assert old.call("snapshot")["snapshot"]["id"] == "good"
            assert old.call("stop")["ok"]
            assert proc.wait(10) == 0
            assert old.call("health")["code"] == "offline"
        finally:
            if proc.poll() is None:
                proc.terminate()
                proc.wait(10)
    print("legacy pipe: offline ready busy single writer stale endpoint 256 cancellation snapshot restart OK")


if __name__ == "__main__":
    if len(sys.argv) == 3:
        root = Path(sys.argv[2])
        configure(root)
        publish = old.publish

        def mark_writer(address):
            # A venv launcher may own the Popen PID instead of the service.
            (root / "writer.pid").write_text(str(old.os.getpid()))
            return publish(address)

        old.publish = mark_writer
        with patch.object(old.connector, "Connector"), patch.object(old.core, "scan", limited_scan):
            old.serve()
    else:
        with tempfile.TemporaryDirectory(prefix="vault-service-") as directory:
            run(Path(directory))
