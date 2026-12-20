"""Generate two independent legacy samples, with no installed data paths."""
from contextlib import closing
from pathlib import Path
import hashlib
import os
import json
import sqlite3
import subprocess
import sys
import tempfile
import types

VAULT = "96d49c787e21f0d4d57f4f21fabd0e477ac00d46"
PUBLIC = "5dd2377dbc502d1f303ed6bd38ceb14138e55835"
INTERNAL = "1e2190377fc2a3da5ac5327706e090af59cdfe3b"


def git(repo, *args):
    return subprocess.check_output(["git", "-C", repo, *args])


def assistant(repo, rev, dest):
    dest.mkdir()
    for path in git(repo, "ls-tree", "--name-only", rev).decode().splitlines():
        if path.endswith(".ts") or path in ("package.json", "win32-x64.json"):
            (dest / path).write_bytes(git(repo, "show", rev + ":" + path))
    subprocess.run(["node", "--input-type=module", "-e",
                    Path(__file__).with_name("followup.mjs").read_text(encoding="utf-8")],
                   cwd=dest, check=True, env={**os.environ,"WITCHUP_ASSISTANT_HOME":str(dest),
                                             "FIXTURE_VARIANT":dest.name})
    # Exercise the actual ledger with a local callback. Keep IDs identical
    # across versions to detect accidental overwrites in the new archive.
    subprocess.run(["node", "--input-type=module", "-e", """
        import { Ledger } from './ledger.ts';
        import { reviewWorker } from './worker.ts';
        import { configure } from './providers.ts';
        import { requestFor } from './observe.ts';
        import { writeFileSync, mkdirSync } from 'node:fs';
        import { resolve } from 'node:path';
        const key='11111111-1111-4111-8111-111111111111';
        const installation={observerDevice:key,projectId:key,checkout:resolve('same-repo')};
        if(requestFor('home.cpu',installation).device!==key)throw Error('observation');
        writeFileSync('installation.json', JSON.stringify(installation));
        mkdirSync('same-repo');
        const job={request:key,execution:key,repo:installation.checkout,base:'a'.repeat(40),
                   prompt:'excluded-marker',device:key,snapshot:key};
        writeFileSync('job.json',JSON.stringify(job));
        const provider=process.env.FIXTURE_PROVIDER;
        const base=provider==='openai'?'https://example.invalid/v1':'http://127.0.0.1:11434';
        const protect=()=> 'excluded-marker';
        await configure('configure',protect,{base,model:'fixture',provider,secret:'synthetic'});
        const cfg=await configure('settings',protect);
        if(!cfg.hasKey||cfg.provider!==provider||cfg.model!=='fixture')throw Error('provider');
        const l = new Ledger('./executions.sqlite');
        const args=['request','fixture','chat','synthetic'];
        const result=l.launch(...args,()=>({operationId:'op',session:'excluded-marker',runtime:'host'}));
        if(l.launch(...args,()=>{throw Error('replay')}).id!==result.id) throw Error('duplicate');
        l.db.prepare('UPDATE executions SET id=? WHERE id=?').run('same-id',result.id);
        if(l.get('same-id').phase!=='active') throw Error('phase');
        // Interrupted close as stored in the optional legacy table.
        // No terminal, runtime or live process is accessed.
        l.db.exec("CREATE TABLE closing(id TEXT PRIMARY KEY, pids TEXT NOT NULL)");
        l.db.prepare('INSERT INTO closing VALUES(?,?)').run('same-id','excluded-marker');
        l.close();
        let calls = 0;
        const report = {issues:[],impact:[],suggestions:[],evidence:['excluded-marker'],unverified:[]};
        const worker=reviewWorker('./reviews.sqlite',async s=>{
            calls++;
            if(s.Ticket.id==='unknown')throw Error('interrupted');
            return report;
        });
        for(const id of ['delivered','unknown','unknown','pending']){
            const channel={online:()=>true,review:async op=>{
                if(op==='take') return {reviewId:id,version:'v1',snapshot:{Ticket:{id}}};
                if(id==='pending')throw Error('lost_ack');
                return {ok:true};
            }};
            try {await worker.run(channel)}
            catch(e){if(!['review_unverified','lost_ack'].includes(e.message))throw e}
        }
        if(calls!==3)throw Error('repeated inference');
        worker.close();
    """], cwd=dest, check=True, env={**os.environ,"WITCHUP_ASSISTANT_HOME":str(dest),
                                    "FIXTURE_PROVIDER":"openai" if rev == PUBLIC else "ollama"})
    home = json.loads(git(repo, "show", rev + ":home.example.json"))
    home.update(enabled=True, projectId="11111111-1111-4111-8111-111111111111",
                historyProviderPath=str(dest / "absent.py"))
    (dest / "home.json").write_text(json.dumps(home), encoding="utf-8")
    (dest / "home_config.py").write_bytes(git(repo, "show", rev + ":home_config.py"))
    subprocess.run([sys.executable, "-I", "-c",
                    "import runpy,pathlib; load=runpy.run_path('home_config.py')['load']; "
                    "assert load(pathlib.Path('home.json')) is not None"], cwd=dest, check=True)


def vault(dest, project):
    from witchup_vault import engine, ops, core, business, sync
    ops.ROOT = dest
    core.DATA = dest
    dest.mkdir(exist_ok=True)
    project.mkdir()
    req = dict(project="fixture", root=str(project), version=0)
    assert business.dispatch("project_save", req)["project"]["version"] == 1
    assert business.dispatch("project_save", req)["code"] == "conflict"
    req["version"] = 1
    assert business.dispatch("project_archive", req)["project"]["archived"]
    assert project.is_dir()
    core.save("settings.json", dict(roots=[str(project)], flows=[], online=True,
                                    backend="excluded-marker"))
    core.save("known_runtime.json", ["fixture-runtime"])
    assert core.load("known_runtime.json", []) == ["fixture-runtime"]
    log = sync.Audit(dest / "activity.sqlite")
    event = types.SimpleNamespace(device="device", project="fixture", task="task",
                                  id="execution", actor="user", action="scan")
    assert log.reserve(event) and not log.reserve(event)
    device = types.SimpleNamespace(id="device", post=lambda _, b: dict(
        device=b["device"], ack=[x["event"] for x in b["events"]]))
    log.exchange(device, types.SimpleNamespace(project=types.SimpleNamespace(key="fixture"), enabled=False))
    log.record(event, "revoked", "user", 777)
    with log.db() as audit:
        assert audit.execute("SELECT state,sent FROM events ORDER BY rowid").fetchall() == [
            ("requested", 1), ("revoked", 0)]
    for stamp, value in [(1, 21), (2, 34), (2, 34)]:
        points, changes = engine.history("local", stamp, {"folder": value}, dest)
    assert len(points) == 2 and changes == [("folder", 13, True)]
    hold = dest / ".witchup-vault-hold"
    hold.mkdir()
    (hold / "item").write_bytes(b"fixture")
    with closing(ops.db()) as con, con:
        con.execute("INSERT INTO rules VALUES('private','exclude')")
        con.execute("INSERT INTO prefs VALUES('armed','true')")
        con.execute("INSERT INTO vault VALUES(?,?,?,?,?,?,?,?,?,?)",
                    ("a", 1, "restore", "item", 7, None,
                     hashlib.sha256(b"fixture").hexdigest(), "隔离", "test", "local"))
    assert ops.pref("armed") is True
    for k, v in dict(auto_sessions=True, daily=True, expiry=True, startup=True,
                     hour=10, limit=100, delta=20, ran="2026-01-02", purged="2026-01-02").items():
        ops.setting(k, v)
        assert ops.pref(k) == v
    bench = {str(project / variant / "same.safetensors"): variant + " 2s"
             for variant in ["a", "b"]}
    core.save("bench.json", bench)
    assert core.load("bench.json", {}) == bench
    from witchup_vault import lifecycle
    lifecycle.W = project
    tree = str(project / "work")
    cache = dict(time=1, rows={tree: ["old", 20, 7, "excluded-marker", "excluded-marker"]})
    core.save(lifecycle.CACHE, cache)
    restored, stamp = lifecycle.restore(core.load(lifecycle.CACHE, {}))
    assert stamp == 1 and restored[Path(tree)][1:3] == (20, 7)
    jobs = {k: dict(id=k, mode="full", state=k, message="excluded-marker")
            for k in ["running", "cancelled", "done"]}
    core.save("jobs.json", jobs)
    assert core.load("jobs.json", {}) == jobs
    # Decoys outside the closed list of data sources. Do not import endpoint,
    # configuration, session or plugin material.
    for name in ["endpoint.json", ".codex/sessions/marker.json", ".dsh/marker.json",
                 ".mcp.json", "credentials.json"]:
        f = dest / name
        f.parent.mkdir(exist_ok=True, parents=True)
        f.write_bytes(b"excluded-marker")


def review(project):
    # Only the disposable project below is used. Exercise original serialization,
    # CurrentUser protection and metadata, without enabling a legacy dispatcher.
    from witchup_vault import edits
    path = project / "example.txt"
    path.write_bytes("旧版\r\n".encode())
    old = edits.read(project, path.name)
    new = "新版\r\n"
    key = "a" * 64
    record = dict(id=key, project="fixture", version=1, state="applied",
                  root=edits.identity(project), created=1, nonce="b" * 32,
                  files=[dict(old, new=new, after=edits.sha(new.encode()))])
    path.write_bytes(new.encode())
    edits.persist(record)
    assert edits.load(key) == record
    return edits.journal(key).read_bytes()


def recover(root, project, sealed):
    from witchup_vault import edits, ops
    path = project / "example.txt"
    key = "a" * 64
    source = edits.journal(key)
    ops.ROOT = root / "rollback"
    try:
        assert edits.journal(key).read_bytes() == sealed
        batch = edits.load(key)
        assert batch["root"] == edits.identity(project) and batch["state"] == "applied"
        after = path.read_bytes()
        assert after == "新版\r\n".encode()
        path.write_bytes(b"conflict")
        try:
            edits.rollback(project, batch)
            raise AssertionError("unexpected overwrite")
        except FileExistsError:
            assert edits.load(key)["state"] == "recovering"
            assert path.read_bytes() == b"conflict"
        path.write_bytes(after)
        edits.rollback(project, edits.load(key))
        assert edits.load(key)["state"] == "rolled_back"
        assert path.read_bytes() == "旧版\r\n".encode()
        identity = ops.proof(path)
        edits.rollback(project, edits.load(key))
        assert ops.proof(path) == identity
        assert source.read_bytes() == sealed
        print("PASS original Vault rollback on staged copy, conflict retained, repeated restore unchanged")
    finally:
        ops.ROOT = root


def main():
    vault_repo, public_repo, internal_repo = sys.argv[1:4]
    profile = "release" if "--desktop" in sys.argv else "debug"
    probe = Path("target", profile, "examples", "migrate.exe").resolve()
    with tempfile.TemporaryDirectory(prefix="migration-") as base:
        pkg = Path(base) / "witchup_vault"
        pkg.mkdir()
        (pkg / "__init__.py").touch()
        for module in ("CDrive", "DiskCare", "engine", "locking", "ops", "advice",
                       "sync", "business", "core", "catalog", "lifecycle",
                       "edits", "execution", "device"):
            p = module + ".py"
            (pkg / p).write_bytes(git(vault_repo, "show", VAULT + ":witchup_vault/" + p))
        sys.path.insert(0, base)
        sys.modules["psutil"] = types.ModuleType("psutil")
        for name in ("Review", "Studio", "controls", "models", "projects"):
            sys.modules["witchup_vault." + name] = types.ModuleType(name)
        for sample in ("first", "second"):
            root = Path(base) / sample
            root.mkdir()
            # The legacy editor must refuse writing inside its own data root.
            project = Path(base) / (sample + " 测试 project")
            vault(root, project)
            sealed = review(project)
            (root / "alias.sqlite").hardlink_to(root / "timeline.sqlite")
            assistant(public_repo, PUBLIC, root / "public")
            assistant(internal_repo, INTERNAL, root / "internal")
            # Leave a committed change in the WAL with its writer idle.
            with closing(sqlite3.connect(root / "actions.db")) as db:
                db.execute("PRAGMA journal_mode=WAL")
                db.execute("PRAGMA wal_autocheckpoint=0")
                db.execute("INSERT INTO rules VALUES('wal-only','exclude')")
                db.commit()
                assert (root / "actions.db-wal").stat().st_size > 32
                print(sample, "legacy snapshots=2 delta=13 rules=2 held=1 active=2 events=2 project=v2 archived", flush=True)
                if "--baseline" not in sys.argv:
                    (root / "synthetic-only").write_bytes(b"migration fixture v1")
                    if "--desktop" in sys.argv:
                        desktop = Path(sys.argv[sys.argv.index("--desktop") + 1]).resolve(strict=True)
                        plan = dict(sources=[dict(role=role, root=str(folder)) for role, folder in
                                             (("vault", root), ("vault", root), ("internal", root / "internal"),
                                              ("public", root / "public"))],
                                    review=str(root / ("review-" + "a" * 64 + ".dpapi")), exclusions=[])
                        for source in plan["sources"][:2]:
                            source["hold"] = str(root / ".witchup-vault-hold")
                        def preflight(selection, expected=30):
                            result = subprocess.run([desktop, "--migration-preflight"], cwd=root,
                                                    input=json.dumps(selection).encode(), capture_output=True, timeout=60)
                            assert b"excluded-marker" not in result.stdout + result.stderr
                            data = json.loads(result.stdout)
                            assert result.returncode == expected and data["cutover"] is False, data
                            return data

                        report = preflight(plan)
                        assert (report["rows"], report["pending"], report["aliases"]) == (47, 21, 1)
                        assert report["failed"] == report["missing"] == 0 and report["restore_verified"]
                        assert report["holds"] == dict(verified=1, missing=0, changed=0, unexpected=0, unchecked=0)
                        offline = dict(plan, sources=plan["sources"][:-1] +
                                       [dict(role="public", root=str(root / "absent-volume"))])
                        preflight(offline, 31)
                        # Mutate only the alternate synthetic hold, leaving the original intact.
                        alternate = root / ".disksense-hold"
                        alternate.mkdir()
                        fault = dict(plan, sources=[dict(s, hold=str(alternate)) if s["role"] == "vault" else s
                                                    for s in plan["sources"]])
                        assert preflight(fault)["holds"]["missing"] == 1
                        (alternate / "item").write_bytes(b"changed")
                        assert preflight(fault)["holds"]["changed"] == 1
                        assert (alternate / "item").read_bytes() == b"changed"
                        assert (root / ".witchup-vault-hold" / "item").read_bytes() == b"fixture"
                        assert preflight(plan) == report
                        resume = dict(plan, expected_checkpoint=report["checkpoint"])
                        with (root / "writer.lock").open("a+b") as writer:
                            import msvcrt
                            msvcrt.locking(writer.fileno(), msvcrt.LK_NBLCK, 1)
                            assert preflight(resume, 33)["error"] == "legacy_writer_busy"
                            assert writer.tell() == 0
                        assert (root / "writer.lock").read_bytes() == b""
                        print("PASS packaged live Vault writer blocked, idle lock retained")
                        assert preflight(resume)["matches_checkpoint"] is True
                        preflight(dict(plan, expected_checkpoint=None), 31)
                        # Commit a same-count update into the live synthetic WAL.
                        # Restoring a stale snapshot must never undo that write.
                        with db:
                            db.execute("UPDATE rules SET rule='include' WHERE path='wal-only'")
                        changed = preflight(resume, 32)
                        assert changed["matches_checkpoint"] is False
                        assert changed["domains"] == report["domains"]
                        assert db.execute("SELECT rule FROM rules WHERE path='wal-only'").fetchone() == ("include",)
                        with db:
                            db.execute("INSERT INTO rules VALUES('after-freeze','exclude')")
                        assert preflight(resume, 32)["rows"] == report["rows"] + 1
                        assert db.execute("SELECT COUNT(*) FROM rules").fetchone() == (3,)
                        # Only the fixture writer resets the test data for the legacy probe.
                        with db:
                            db.execute("DELETE FROM rules WHERE path='after-freeze'")
                            db.execute("UPDATE rules SET rule='exclude' WHERE path='wal-only'")
                        assert preflight(resume)["matches_checkpoint"] is True
                        print("PASS packaged checkpoint, same-count WAL update and new rule retained")
                        print("PASS packaged unavailable source, missing and changed hold, repeat after recovery")
                        print("PASS packaged preflight, 47 rows, 21 pending, duplicate root collapsed, no switch")
                    subprocess.run([probe], cwd=root, check=True)
                    recover(root, project, sealed)
                assert db.execute("SELECT COUNT(*) FROM rules").fetchone() == (2,)


if __name__ == "__main__":
    main()
