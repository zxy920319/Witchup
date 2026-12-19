"""Pass the locally built checker and two known signed 051 payload directories."""
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def main(exe, old, target, old_pin, target_pin):
    if not __debug__:
        raise RuntimeError("Run without Python optimization")
    host, worker = "witchup-desktop.exe", "witchup-file-worker.exe"
    names = (host, worker, "components.json")
    idle = dict(scans=0, transfers=0, holds=0, delegations=0, approvals=0, receipts=0, unknown=False)

    def snapshot():
        return [digest(p / name) for p in (old, target) for name in names]

    def selection(folder):
        return dict(directory=str(folder), manifest_sha256=digest(folder / "components.json"))

    checker = [exe, "--update-check"] if exe.name == host else [exe]

    def compare(expected, current=old, new=target, pending=idle, pin=None):
        proposed = selection(new)
        if pin:
            proposed["manifest_sha256"] = pin
        body = json.dumps(dict(current=selection(current), target=proposed, pending=pending)).encode()
        proc = subprocess.run(checker, input=body, timeout=30, capture_output=True)
        assert proc.returncode == (50 if expected == "verification_failed" else 0), proc.stdout
        report = json.loads(proc.stdout)
        assert report["decision"] == expected, report
        assert all(report[k] is False for k in ("activation", "download", "replay"))
        assert "directory" not in report and not proc.stderr
        return report

    def runtime(directory, version, expected):
        # Only run exact lab binaries after inventory and publisher verification.
        system = Path(os.environ["SystemRoot"])
        env = dict(SystemRoot=str(system), WINDIR=str(system), PATH=str(system / "System32"),
                   TEMP=str(directory), TMP=str(directory))
        result = subprocess.run([directory / host, "--self-check"], cwd=directory, env=env,
                                capture_output=True, stdin=subprocess.DEVNULL, timeout=30)
        check = json.loads(result.stdout)
        assert result.returncode == check["exit_code"] == expected, check
        assert check["worker"] == ("verified" if not expected else "mismatch")
        assert check["version"] == version and check["protocol"] == "WF01"
        assert check["tool_trust"] == "not_granted"
        if expected == 0:
            probe = subprocess.run([directory / worker, "--version"], env=env, cwd=directory,
                                   capture_output=True, stdin=subprocess.DEVNULL, timeout=30, check=True)
            assert probe.stdout.decode().strip() == f"witchup-file-worker {version} WF01"

    before = snapshot()
    assert before[2] == old_pin.lower() and before[5] == target_pin.lower()
    compare("no_update", new=old)
    pair = compare("staged_self_check_required")
    assert pair["changed"] == [host, worker]
    compare("rollback_review", target, old)
    compare("defer", pending=None)
    for key in idle:
        compare("defer", pending={**idle, key: True if key == "unknown" else 1})
    print("PASS same, upgrade, downgrade, unknown and all busy states", flush=True)
    with tempfile.TemporaryDirectory(prefix="更新 验证 ") as scratch:
        root = Path(scratch)
        for i, folder in enumerate((old, target)):
            for name in names:
                shutil.copyfile(folder / name, root / name)
            assert [digest(root / name) for name in names] == before[i * 3:i * 3 + 3]
            runtime(root, pair["target" if i else "current"], 0)
        print("PASS both staged host and worker versions, protocol and embedded pins")
        inventory = root / "components.json"
        data = inventory.read_bytes()
        for key, value in (("architecture", "arm64"), ("protocol_max", "WF02"),
                           ("signer", "0" * 40), ("version", "0.1.9")):
            manifest = json.loads(data)
            for record in manifest["components"]:
                record[key] = value
            inventory.write_text(json.dumps(manifest), encoding="utf-8")
            compare("verification_failed", new=root)
        inventory.write_bytes(data + b" ")
        compare("verification_failed", new=root, pin=digest(target / "components.json"))
        inventory.write_bytes(data.replace(b"{", b'{"schema":1,', 1))
        compare("verification_failed", new=root)
        inventory.write_bytes(data)
        shutil.copyfile(old / worker, root / worker)
        compare("verification_failed", new=root)
        manifest = json.loads(data)
        record = next(c for c in manifest["components"] if c["path"] == worker)
        record["sha256"] = digest(root / worker)
        inventory.write_text(json.dumps(manifest), encoding="utf-8")
        # A re-described pair of genuine binaries still needs the host pin check.
        compare("staged_self_check_required", new=root)
        assert digest(root / worker) == before[1] and digest(root / host) == before[3]
        runtime(root, pair["target"], 21)
        print("PASS genuine mismatched Worker refused by staged host")
        damaged = bytearray((root / worker).read_bytes())
        damaged[4096] ^= 1
        (root / worker).write_bytes(damaged)
        record["sha256"] = digest(root / worker)
        inventory.write_text(json.dumps(manifest), encoding="utf-8")
        compare("verification_failed", new=root)
        (root / worker).unlink()
        compare("verification_failed", new=root)
    assert before == snapshot()
    print("PASS publisher, protocol, architecture, digest, duplicate keys, mixed pair, tampering and missing file")


if __name__ == "__main__":
    exe, *sources = [Path(value).resolve(strict=True) for value in sys.argv[1:4]]
    with tempfile.TemporaryDirectory(prefix="版本 样本 ") as scratch:
        copies = [Path(scratch) / label for label in ("current", "target")]
        for folder, source in zip(copies, sources):
            folder.mkdir()
            for name in ("components.json", "witchup-desktop.exe", "witchup-file-worker.exe"):
                shutil.copyfile(source / name, folder / name)
        main(exe, *copies, *sys.argv[4:])
