"""Pass the locally built checker and two known signed 051 payload directories."""
import hashlib
import json
import os
from pathlib import Path
import shutil
import sqlite3
import subprocess
import sys
import tempfile
from contextlib import closing


def recovery_requests(checker):
    def request(expected, **payload):
        result = subprocess.run(checker, input=json.dumps(payload).encode(),
                                capture_output=True, timeout=30)
        assert result.returncode == (50 if expected == "verification_failed" else 0)
        report = json.loads(result.stdout)
        assert report["decision"] == expected, report
        assert not any(report[k] for k in ("activation", "download", "replay", "restore", "restore_grants"))
        return report
    return request


def recovery(checker):
    request = recovery_requests(checker)

    with tempfile.TemporaryDirectory(prefix="升级 中断 ") as scratch:
        db = Path(scratch) / "wumode.db"
        with closing(sqlite3.connect(db)) as conn:
            conn.execute("PRAGMA journal_mode=WAL")
            conn.execute("CREATE TABLE edits(body TEXT)")
            conn.execute("INSERT INTO edits VALUES('before')")
            conn.commit()
            request("verification_failed", operation="checkpoint", directory=scratch)
        first = request("checkpoint_recorded", operation="checkpoint", directory=scratch)
        check = dict(operation="reconcile", directory=scratch, checkpoint=first["checkpoint"],
                     installed="0.1.0", registered="0.1.0", running="0.1.0", launch="verified",
                     outcome_unknown=False, receipts_pending=False)
        request("versions_match", **check)
        failed = dict(check, launch="failed", running=None)
        assert request("manual_reconciliation", **failed)["actions"] == ["review_compatible_repair"]
        # Stop only this disposable Python fixture after commit, before SQLite close.
        code = """import os, sqlite3
c = sqlite3.connect("wumode.db")
c.execute("PRAGMA wal_autocheckpoint=0")
c.execute("UPDATE edits SET body='after!'")
c.execute("PRAGMA user_version=2")
c.commit()
os._exit(73)
"""
        assert subprocess.run([sys.executable, "-I", "-c", code], cwd=scratch, timeout=15).returncode == 73
        wal = Path(scratch) / "wumode.db-wal"
        assert wal.stat().st_size > 32
        before = digest(db), digest(wal)
        lost = dict(check, launch="unknown", registered="0.1.1", running=None,
                    outcome_unknown=True, receipts_pending=True)
        report = request("manual_reconciliation", **lost)
        assert report == request("manual_reconciliation", **lost)
        assert report["actions"] == ["preserve_changed_databases", "reconcile_installer_registration",
                                     "reconcile_file_and_task_effects", "retain_pending_receipts",
                                     "locate_existing_process"]
        assert before == (digest(db), digest(wal))
        with closing(sqlite3.connect(db)) as conn:
            assert conn.execute("PRAGMA user_version").fetchone() == (2,)
            assert conn.execute("SELECT body FROM edits").fetchone() == ("after!",)
        print("PASS committed WAL after interrupted writer, startup failure and lost receipt preserved")


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def main(exe, old, target, old_pin, target_pin):
    if not __debug__:
        raise RuntimeError("Run without Python optimization")
    host, worker = "WuMode.exe", "WuMode-File-Worker.exe"
    names = (host, worker, "components.json")
    idle = dict(scans=0, transfers=0, holds=0, delegations=0, approvals=0, receipts=0, unknown=False)

    def snapshot():
        return [digest(p / name) for p in (old, target) for name in names]

    def selection(folder):
        return dict(directory=str(folder), manifest_sha256=digest(folder / "components.json"))

    checker = [exe, "--update-check"] if exe.name == host else [exe]
    recovery(checker)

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
            assert probe.stdout.decode().strip() in {
                f"wumode-file-worker {version} WF01",
                f"witchup-file-worker {version} WF01",
            }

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
    # Disposable two-slot rehearsal only. No registered product or real data.
    with tempfile.TemporaryDirectory(prefix="切换 回退 ") as scratch:
        lab = Path(scratch)
        slots = {"previous": old, "candidate": target}
        active = lab / "active"
        database = lab / "wumode.db"

        def choose(label):
            marker = lab / "next"
            marker.write_text(label, encoding="ascii")
            os.replace(marker, active)

        def selected():
            return slots[active.read_text(encoding="ascii")]

        choose("previous")
        runtime(selected(), pair["current"], 0)
        with closing(sqlite3.connect(database)) as conn:
            conn.executescript("""
                CREATE TABLE history(seq INTEGER PRIMARY KEY, phase TEXT, ack INTEGER);
                INSERT INTO history VALUES(1,'intent',1);
                CREATE TABLE grants_live(id INTEGER PRIMARY KEY);
                INSERT INTO grants_live VALUES(1);
            """)
        request = recovery_requests(checker)
        checkpoint = request("checkpoint_recorded", operation="checkpoint", directory=scratch)
        runtime(target, pair["target"], 0)
        choose("candidate")
        runtime(selected(), pair["target"], 0)
        with closing(sqlite3.connect(database)) as conn:
            conn.executescript("""
                BEGIN;
                PRAGMA user_version=2;
                INSERT INTO history VALUES(2,'uncertain',0);
                DELETE FROM grants_live;
                COMMIT;
            """)
        committed = digest(database)
        # Lose the staged executable before the next launch. Only the private
        # copy moves. Re-check the old slot before switching the marker back.
        missing = target / host
        saved = target / "held.bin"
        missing.rename(saved)
        try:
            try:
                runtime(selected(), pair["target"], 0)
            except FileNotFoundError as error:
                assert error.winerror == 2, error
            else:
                raise AssertionError("missing candidate unexpectedly launched")
            compare("verification_failed", new=selected(), pin=target_pin)
            evidence = dict(operation="reconcile", directory=scratch,
                            checkpoint=checkpoint["checkpoint"], installed=pair["target"],
                            registered=pair["target"], running=None, launch="failed",
                            outcome_unknown=True, receipts_pending=True)
            actions = request("manual_reconciliation", **evidence)["actions"]
            assert actions == ["preserve_changed_databases", "reconcile_file_and_task_effects",
                               "retain_pending_receipts", "review_compatible_repair"]
            assert [digest(old / name) for name in names] == before[:3]
            compare("no_update", new=old, pin=old_pin)
            runtime(old, pair["current"], 0)
            choose("previous")
            runtime(selected(), pair["current"], 0)
            evidence.update(installed=pair["current"], registered=pair["current"],
                            running=pair["current"], launch="verified")
            assert request("manual_reconciliation", **evidence)["actions"] == actions[:-1]
        finally:
            saved.rename(missing)
        assert before == snapshot()
        assert committed == digest(database)
        with closing(sqlite3.connect(database.as_uri() + "?mode=ro", uri=True)) as conn:
            assert conn.execute("PRAGMA user_version").fetchone() == (2,)
            assert conn.execute("SELECT * FROM history ORDER BY seq").fetchall() == [
                (1, "intent", 1), (2, "uncertain", 0)]
            assert conn.execute("SELECT count(*) FROM grants_live").fetchone() == (0,)
        print("PASS isolated slot fallback after launch failure, data and pending event preserved")
    with tempfile.TemporaryDirectory(prefix="更新 验证 ") as scratch:
        root = Path(scratch)
        # A partial transfer must not affect the current pair or be mistaken
        # for a compatible package even if a complete inventory arrived first.
        shutil.copyfile(target / "components.json", root / "components.json")
        for component in (host, worker):
            with (target / component).open("rb") as stream:
                (root / component).write_bytes(stream.read(4096))
            compare("verification_failed", new=root, pin=target_pin)
            assert before == snapshot()
            shutil.copyfile(target / component, root / component)
        compare("staged_self_check_required", new=root, pin=target_pin)
        print("PASS interrupted component downloads simulated locally, source unchanged, complete retry verified")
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
        manifest = json.loads(data)
        shutil.copyfile(old / host, root / host)
        next(c for c in manifest["components"] if c["path"] == host)["sha256"] = before[0]
        inventory.write_text(json.dumps(manifest), encoding="utf-8")
        compare("worker_requires_matching_host", new=root)
        assert digest(root / host) == before[0] and digest(root / worker) == before[4]
        runtime(root, pair["current"], 21)
        shutil.copyfile(target / host, root / host)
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
            for name in ("components.json", "WuMode.exe", "WuMode-File-Worker.exe"):
                shutil.copyfile(source / name, folder / name)
        main(exe, *copies, *sys.argv[4:])
