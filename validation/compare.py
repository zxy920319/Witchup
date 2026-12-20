"""Test driver only. The pinned legacy modules stay in a disposable directory."""
from pathlib import Path
import ctypes, json, os, subprocess, sys, tempfile, uuid

REV = "96d49c787e21f0d4d57f4f21fabd0e477ac00d46"
MODE = "release" if "--optimized" in sys.argv and "--profile" in sys.argv else "debug"
SCAN = (Path("target") / MODE / "examples/scan.exe").resolve(strict="--profile" not in sys.argv)
kernel = ctypes.WinDLL("kernel32", use_last_error=True)
kernel.GetCompressedFileSizeW.restype = ctypes.c_uint32

def run(root):
    p = subprocess.run([SCAN], cwd=root, capture_output=True, check=True)
    return json.loads(p.stdout), p.stdout + p.stderr

def sample(root):
    long = root.joinpath(*(["中文路径" * 7] * 10))
    long.mkdir(parents=True)
    (long/"sample.db").write_bytes(b"fixture")
    (root/"denied").mkdir()
    (root/"denied"/"ignore").touch()
    (root/".disksense-hold").mkdir()
    (root/"first").write_bytes(b"repeat")
    (root/"second").write_bytes(b"repeat")
    (root/"link").hardlink_to(long/"sample.db")
    sparse = root/"sparse"
    sparse.touch()
    subprocess.run(["fsutil","sparse","setflag",sparse],check=True,capture_output=True)
    with sparse.open("r+b") as s:
        s.seek(1048576)
        s.write(b"x")
    subprocess.run(["fsutil","sparse","setrange",sparse,"0","1048576"],check=True,capture_output=True)
    assert kernel.GetCompressedFileSizeW(str(sparse),None)<1048576
    offline = root/"offline"
    offline.touch()
    assert kernel.SetFileAttributesW(str(offline),0x1000)
    return offline

def legacy(root):
    from witchup_vault import CDrive, engine
    dup = engine.Duplicates(0)
    protected = allocated = 0
    def observe(path,s):
        nonlocal protected, allocated
        dup.add(path,s)
        protected += engine.file_review(path,s.st_mtime,{}, {})[1]=="保护"
        allocated += kernel.GetCompressedFileSizeW(path,None)
    def listing(path):
        if Path(path).name == "denied":
            raise PermissionError()
        return os.scandir(path)
    try:
        summary=CDrive.collect(str(root),observe,listing)["summary"]
        summary[6]=0
        return dict(summary=summary,protected=protected,allocated=allocated,duplicates=len(dup.finish()))
    finally:
        dup.close()

def desktop(root, old, standard):
    # Create a sharing violation in the same subtree as the old injected refusal.
    # No ACL on the host or on supplied paths is changed.
    kernel.CreateFileW.restype=ctypes.c_void_p
    h=kernel.CreateFileW(str(root/"denied"/"ignore"),0x80000000,0,None,3,128,None)
    if h==ctypes.c_void_p(-1).value:
        raise ctypes.WinError(ctypes.get_last_error())
    try:
        result=subprocess.check_output([SCAN.with_name("compare.exe")],cwd=root,text=True)
    finally:
        kernel.CloseHandle(ctypes.c_void_p(h))
    values=list(map(int,result.split()))
    print("isolated desktop",values)
    assert values==[old["summary"][1],old["summary"][0],standard,old["protected"],old["duplicates"]*2,1,1,1]

def advice():
    from witchup_vault import engine
    import time
    labels = {"保护":"protect","核查下载":"download","旧临时文件":"temporary","保留":"keep"}
    with tempfile.TemporaryDirectory(prefix="probe057-") as tmp:
        root = Path(tmp)
        expected = {}
        for folder, ext in [("Cache","tmp"), ("Logs","log"), ("CrashDumps","dmp"),
                            ("src","part"), ("src","crdownload"), ("src","incomplete"),
                            ("Documents","tmp"), ("models","gguf"), ("src","unknown")]:
            for days in (13,14,29,30,31):
                path = root / folder / f"{days}.{ext}"
                path.parent.mkdir(exist_ok=True)
                path.write_bytes(b"fixture")
                when = time.time() - days*86400 - 5
                os.utime(path, (when,when))
                source, label, reason = engine.file_review(str(path), when, {}, {})
                assert source and reason
                assert {"保护":"管理", "核查下载":"14", "旧临时文件":"30", "保留":"暂无足够证据"}[label] in reason
                if ext == "unknown":
                    assert label == "保留"
                expected[str(path.relative_to(root))] = labels[label]
        actual = json.loads(subprocess.check_output([SCAN.with_name("compare.exe"), "--advice"], cwd=root))
        assert actual == expected and set(actual.values())==set(labels.values())
        print("daily V10-11 file_review cases=45 matched", {k:list(actual.values()).count(k) for k in labels.values()})


def parity_hold_lifecycle():
    import time
    from witchup_vault import ops
    with tempfile.TemporaryDirectory(prefix="probe057-") as work, tempfile.TemporaryDirectory() as state:
        root = Path(work)
        ops.ROOT = Path(state)
        ops.rule(root, "白名单")
        tickets = {}
        for name in ("busy", "restore", "tamper", "purge"):
            path = root / (name + ".tmp")
            path.write_bytes(b"fixture")
            stamp = time.time() - 31 * 86400 - 30
            os.utime(path, (stamp, stamp))
            tickets[name] = ops.ticket(path, "低风险")
        def denied(call):
            try:
                call()
            except (OSError, ValueError):
                return
            raise AssertionError("unexpected legacy success")
        with (root / "busy.tmp").open("rb"):
            denied(lambda: ops.hold(tickets["busy"]))
            good = ops.hold(tickets["restore"])
        assert (root / "busy.tmp").read_bytes() == b"fixture"
        conflict = root / "restore.tmp"
        conflict.write_bytes(b"conflict")
        denied(lambda: ops.release(good))
        assert conflict.read_bytes() == b"conflict"
        conflict.rename(root / "user-copy")
        ops.release(good)
        assert conflict.read_bytes() == b"fixture"
        bad = ops.hold(tickets["tamper"])
        held = Path(next(r["location"] for r in ops.vault() if r["id"] == bad))
        assert held.resolve().is_relative_to(root.resolve())
        stamp = held.stat().st_mtime_ns
        held.write_bytes(b"changed")
        os.utime(held, ns=(stamp, stamp))
        denied(lambda: ops.release(bad))
        denied(lambda: ops.release(bad, purge=True))
        assert held.read_bytes() == b"changed"
        uid = ops.hold(tickets["purge"])
        ops.release(uid, purge=True)
        assert [r["id"] for r in ops.vault() if r["state"] == "隔离"] == [bad]
        print("legacy busy skipped, conflict retained, exact restore, tamper denied twice, one purged")


def changed_parent():
    from witchup_vault import ops
    import time
    from unittest.mock import patch
    with tempfile.TemporaryDirectory(prefix="probe057-") as tmp, tempfile.TemporaryDirectory() as state:
        base = Path(tmp)
        with patch.object(ops, "ROOT", Path(state)):
            ops.rule(base, "白名单")
            child = base / "child"
            child.mkdir()
            path = child / "30.tmp"
            path.write_bytes(b"fixture")
            stamp = time.time() - 30 * 86400 - 30
            os.utime(path, (stamp, stamp))
            ticket = ops.ticket(path, "低风险")
            assert ops.check_ticket(ticket) == path
            child.rename(base / "moved")
            subprocess.run(["cmd.exe", "/d", "/c", "mklink", "/J", "child", "moved"],
                           cwd=base, check=True, capture_output=True)
            assert path.samefile(base / "moved" / "30.tmp")
            try:
                ops.check_ticket(ticket)
            except ValueError:
                assert path.read_bytes() == b"fixture"
            else:
                raise AssertionError("changed parent unexpectedly accepted")
            print("legacy same file via switched parent rejected")


def temp_rules():
    changed_parent()
    import time
    from unittest.mock import patch
    from witchup_vault import ops
    with tempfile.TemporaryDirectory(prefix="probe057-") as tmp:
        base = Path(tmp).resolve()
        (base / "probe-state").mkdir()
        root = base / "Temp"
        child = root / "protected" / "child"
        child.mkdir(parents=True)
        now = time.time()
        paths = []
        for ext in ("tmp", "dmp", "log", "crdownload", "part", "incomplete", "pyc", "db", "txt"):
            for days in (13, 14, 29, 30, 31):
                path = root / f"{days}.{ext}"
                path.write_bytes(b"fixture")
                stamp = now - days * 86400 - 10
                os.utime(path, (stamp, stamp))
                paths.append(path)
        hidden = child / "hidden.tmp"
        hidden.write_bytes(b"fixture")
        os.utime(hidden, (stamp, stamp))
        paths.append(hidden)
        with patch.object(ops, "L", base), patch.object(ops, "ROOT", base / "legacy"):
            for mode, count in [("protect", 28), ("read", 28), ("remove", 29), ("read", 29)]:
                if mode == "protect":
                    ops.rule(child.parent, "保护")
                    ops.rule(child, "白名单")
                elif mode == "remove":
                    ops.rule(child.parent, "移除")
                rules = ops.rules()
                expected = {str(p.relative_to(root)): {"低风险":"low", "人工复核":"review"}[kind]
                            for p in paths if (kind := ops.category(p, rules, now))}
                actual = json.loads(subprocess.check_output(
                    [SCAN.with_name("compare.exe"), "--temp-rules", mode],
                    cwd=base, env=dict(os.environ, LOCALAPPDATA=str(base))))
                assert actual == expected and len(actual) == count, (mode, actual, expected)
                assert all(p.read_bytes() == b"fixture" for p in paths)
                print("legacy and desktop Temp", mode, count)


def cleanup():
    from witchup_vault import ops
    import time
    with tempfile.TemporaryDirectory(prefix="probe057-") as tmp, tempfile.TemporaryDirectory() as state:
        root = Path(tmp)
        ops.ROOT = Path(state)
        ops.rule(root, "白名单")
        child = root / "protected"
        child.mkdir()
        ops.rule(child, "保护")
        now = time.time()
        expected = {}
        for ext in ("tmp","dmp","log","crdownload","part","incomplete","pyc","db","txt"):
            for days in (13,14,29,30,31):
                path = root / f"{days}.{ext}"
                path.write_bytes(b"fixture")
                stamp = now - days*86400 - 10
                os.utime(path, (stamp, stamp))
                kind = ops.category(path, ops.rules(), now)
                if kind:
                    expected[path.name] = {"低风险":"low", "人工复核":"review"}[kind]
        hidden = child / "hidden.tmp"
        hidden.write_bytes(b"protected")
        os.utime(hidden, (stamp, stamp))
        assert not ops.category(hidden, ops.rules(), now)
        path = root / "30.tmp"
        from unittest.mock import patch
        for label, days in [("永久保留", None), ("重要资料", None), ("不再推荐", None),
                            ("30 天后提醒", 30), ("90 天后提醒", 90)]:
            with patch.object(time, "time", return_value=now):
                ops.remember_choice(path, label)
                assert not ops.category(path, ops.rules(), now)
            if days:
                with patch.object(time, "time", return_value=now + days*86400 - 1):
                    assert ops.preferences()
                with patch.object(time, "time", return_value=now + days*86400):
                    assert not ops.preferences()
            ops.remember_choice(path, "撤销偏好")
            assert ops.category(path, ops.rules(), now) == "低风险"
        print("legacy V76 suppression=5 undo=5 expiry=30/90")
        ops.hold(ops.ticket(path, "低风险"))
        assert not path.exists()
        uid = ops.vault()[0]["id"]
        ops.release(uid)
        assert path.read_bytes() == b"fixture"
        actual = json.loads(subprocess.check_output([SCAN.with_name("compare.exe"), "--cleanup"], cwd=root))
        assert actual == expected and len(actual) == 28
        print("daily V26-32 candidates=28 protected=1 old+new restore=matched")
        # Only the disposable fixtures created here may reach legacy purge.
        entries = {}
        for days in (29, 30, 31):
            sample = root / f"expire-{days}.tmp"
            sample.write_bytes(b"fixture")
            os.utime(sample, (stamp, stamp))
            key = ops.hold(ops.ticket(sample, "低风险"))
            ops.sql("update vault set t=? where id=?", now-days*ops.DAY, key)
            held = Path(next(r["location"] for r in ops.vault() if r["id"] == key))
            assert held.resolve().is_relative_to(root.resolve()) and held.read_bytes() == b"fixture"
            entries[days] = held
        entries[31].write_bytes(b"changed")
        ops.expire()
        assert entries[29].exists() and not entries[30].exists()
        assert entries[31].read_bytes() == b"changed"
        entries[31].write_bytes(b"fixture")
        ops.expire()
        assert not entries[31].exists() and entries[29].exists()
        ops.low_cleanup([ops.ticket(path, "低风险")])
        assert not path.exists() and (root/"31.tmp").read_bytes() == b"fixture"
        print("legacy V33-35 expiry=29 retained,30 removed,31 changed skipped then retried; selected=1 other retained")


def legacy_dependency_preview(package):
    """Run the pinned preview with fixture Git metadata, busy and delivery responses."""
    import ast
    from types import SimpleNamespace
    source = ast.parse((package/"lifecycle.py").read_bytes())
    source.body = [f for f in source.body if isinstance(f, ast.FunctionDef)
                   and f.name in ("dependency_plan","preview")]
    assert len(source.body) == 2
    with tempfile.TemporaryDirectory(prefix="probe057-") as tmp:
        root = Path(tmp)
        dep = root / "node_modules"
        dep.mkdir()
        (dep/"lib").write_bytes(b"original")
        (root/"package.json").write_text("{}")
        (root/"pnpm-lock.yaml").write_text("lock")
        def delivery(_, head):
            if not included:
                raise ValueError("unconfirmed")
            return head
        pj = SimpleNamespace(local_tree=lambda p,manual:dict(ignored=["node_modules"], head="a"*40),
                             git=lambda *a:True,busy=lambda p:occupied)
        env = dict(safe=lambda p:p.is_file(),pj=pj,delivery=delivery,subprocess=subprocess,
                   json=json,os=os,Path=Path)
        exec(compile(source,"lifecycle.py","exec"),env)
        for complete in (False,True):
            if complete:
                for path in (root/"package-lock.json",dep/".package-lock.json"):
                    path.write_text(json.dumps({"packages":{"node_modules/lib":{}}}))
            before={p:p.read_bytes() for p in root.rglob("*") if p.is_file()}
            for included,occupied in [(True,False),(False,False),(True,True)]:
                try:
                    state, proof = env["preview"](root,False)
                except ValueError as exc:
                    assert ("无法证实" if not included else "正在使用") in str(exc)
                    assert not included or occupied
                else:
                    assert included and not occupied and state["rebuild"]==complete and proof=="a"*40
                assert before=={p:p.read_bytes() for p in root.rglob("*") if p.is_file()}
        print("legacy V62 preview missing/complete npm lock, delivery/busy gates, six unchanged")


def legacy_dependency_plan(package):
    """Run only the old planning function. Simulate tool availability and store location."""
    import ast
    from types import SimpleNamespace
    source = ast.parse((package/"projects.py").read_bytes())
    source.body = [f for f in source.body if isinstance(f, ast.FunctionDef) and f.name == "deps"]
    assert len(source.body) == 1
    with tempfile.TemporaryDirectory(prefix="probe057-") as tmp:
        base = Path(tmp)
        root = base/"checkout"
        root.mkdir()
        for name in ("package.json","pnpm-lock.yaml","pyproject.toml","uv.lock"):
            (root/name).touch()
        env = dict(Path=Path, safe=lambda p: True, store_root=lambda p: base/"store",
                   o=SimpleNamespace(protected=lambda *a, **k: False), subprocess=subprocess,
                   PNPM=base/"pnpm", NODE=base/"node", UV=base/"uv")
        exec(compile(source, "projects.py", "exec"), env)
        for tool, folder, flag in (("pnpm","node_modules","--ignore-scripts"),("uv",".venv","--no-build")):
            before = set(root.iterdir())
            def rejected():
                try:
                    env["deps"](root,tool)
                except ValueError:
                    return True
                return False
            assert rejected()
            env[tool.upper()].touch()
            env["NODE"].touch(exist_ok=True)
            plan = env["deps"](root,tool)
            assert flag in plan and "--frozen" in plan and str(base/"store"/tool) in plan
            assert before == set(root.iterdir()) and not (base/"store").exists()
            (root/folder).mkdir()
            assert rejected()
        print("legacy V59 uv+pnpm frozen plans, missing tools and occupied rejected, no install")


def legacy_cache_switch(package):
    """Pinned legacy copy/rollback with synthetic policy, busy and audit inputs."""
    import ast, hashlib, shutil
    from types import SimpleNamespace
    module = ast.parse((package/"projects.py").read_bytes())
    module.body = [f for f in module.body if isinstance(f, ast.FunctionDef) and f.name == "cache_copy"]
    assert len(module.body) == 1
    for failure in ("protected", "busy", "full", "switch", None):
        with tempfile.TemporaryDirectory() as src, tempfile.TemporaryDirectory(dir=Path("target").resolve()) as dst:
            base = Path(src)
            cache, target = base/"uv/cache", Path(dst)/"copy"
            assert cache.drive != target.drive
            cache.mkdir(parents=True)
            data = cache/"item"
            data.write_bytes(b"fixture")
            initial = data.stat().st_ino
            if failure == "protected":
                (cache/".env").touch()
            def switch(_, env):
                assert env == {"GUARD_ORIGIN":str(cache), "GUARD_DEST":str(target)}
                if failure == "switch":
                    raise OSError("injected switch failure")
                assert failure is None and not os.path.lexists(cache)
                subprocess.run(["powershell.exe","-NoProfile","-NonInteractive","-Command",
                    "New-Item -ItemType Junction -Path $env:GUARD_ORIGIN -Target $env:GUARD_DEST -ErrorAction Stop | Out-Null"],
                    check=True, env={"SystemRoot":os.environ["SystemRoot"], **env}, timeout=15)
            ops = SimpleNamespace(protected=lambda *a,**k: False, HOLDS=set(),
                proof=lambda p:(p.stat().st_ino,p.stat().st_mtime_ns,p.stat().st_size),
                sha=lambda p: hashlib.sha256(p.read_bytes()).digest(),
                walk_files=lambda root:(x for x in root.rglob("*") if x.is_file()),audit=lambda *a:None)
            scope = dict(Path=Path, L=base, H=base, o=ops, os=os, shutil=shutil, uuid=uuid,
                safe=lambda p: not p.is_junction() and not p.is_symlink(),
                sub=lambda p,q:p.is_relative_to(q),busy=lambda p:failure=="busy",PS=None,run=switch)
            if failure == "full":
                def no_space(source, dest):
                    assert source == data and dest == target/"item"
                    raise OSError(28, "fixture full")
                scope["shutil"] = SimpleNamespace(copy2=no_space)
            exec(compile(module,"projects.py","exec"),scope)
            try:
                scope["cache_copy"](cache,target)
            except ValueError:
                assert failure in ("protected","busy") and not target.exists()
            except OSError as err:
                if failure == "full":
                    assert err.errno == 28 and not (target/"item").exists()
                else:
                    assert failure=="switch" and str(err)=="injected switch failure"
                    assert (target/"item").read_bytes()==b"fixture"
            else:
                assert failure is None and cache.is_junction() and cache.samefile(target)
                backup, = cache.parent.glob("cache.witchup-vault-backup-*")
                assert (backup/"item").stat().st_ino == initial
            assert data.read_bytes()==b"fixture"
            if failure:
                assert not cache.is_junction() and data.stat().st_ino==initial
    print("legacy V61 protected/busy/full veto, failed switch restored identity, junction + backup verified")


def finished_estimate():
    from witchup_vault import ops
    import ast
    # Extract the pinned standalone size calculation without importing process management.
    source = Path(ops.__file__).with_name("lifecycle.py")
    tree = ast.parse(source.read_bytes())
    tree.body = [node for node in tree.body if
                 (isinstance(node, ast.FunctionDef) and node.name == "measure") or
                 (isinstance(node, ast.Assign) and isinstance(node.targets[0], ast.Name)
                  and node.targets[0].id == "CACHES")]
    assert len(tree.body) == 2
    legacy = {"os": os}
    exec(compile(tree, "lifecycle.py", "exec"), legacy)
    import time
    with tempfile.TemporaryDirectory(prefix="probe057-") as tmp, tempfile.TemporaryDirectory() as state:
        root = Path(tmp)
        ops.ROOT = Path(state)
        ops.W = root
        for name in (".git", "app.py", "package.json", "pnpm-lock.yaml", "pyproject.toml", "uv.lock"):
            (root/name).write_bytes(b"fixture")
        for name in sorted(legacy['CACHES']):
            (root/name).mkdir()
            (root/name/"data").write_bytes(name.encode())
        now = time.time()
        eligible = []
        for name, days in (("app.a.pyc",6),("app.b.PYC",7),("missing.c.pyc",8)):
            path = root/"__pycache__"/name
            path.write_bytes(b"cache")
            stamp = now - days*86400 - 10
            os.utime(path, (stamp, stamp))
            if ops.category(path, ops.rules(), now, session=True):
                eligible.append(name)
        assert eligible == ["app.b.PYC"], eligible
        total, deps, _, links = legacy["measure"](root)
        before = {p:p.read_bytes() for p in root.rglob("*") if p.is_file()}
        new = json.loads(subprocess.check_output([SCAN.with_name("compare.exe"), "--finished"], cwd=root))
        assert not links and (new["total"], new["dependencies"]) == (total, deps), new
        assert new["pnpm"] and new["uv"] and new["candidates"] == 1 and new["bytecode"] == 5
        assert new["samples"] == [[str(Path("__pycache__") / eligible[0]), 5]]
        assert before == {p:p.read_bytes() for p in root.rglob("*") if p.is_file()}
        print(f"finished total={total} deps={deps} caches={len(legacy['CACHES'])} age=6/7/8 eligible=1 unchanged")


def trend():
    from witchup_vault import CDrive, engine
    for parent in (None, Path("target").resolve()):
        with tempfile.TemporaryDirectory(prefix="probe057-", dir=parent) as tmp, \
                tempfile.TemporaryDirectory() as history:
            root = Path(tmp)
            for name in ("tiny", "big", "steady"):
                (root / name).mkdir()
            for n in range(64):
                (root / "tiny" / str(n)).write_bytes(b"x")
            (root / "big/large").write_bytes(b"x" * 4096)
            (root / "steady/same").write_bytes(b"fixed")
            with subprocess.Popen([SCAN.with_name("compare.exe"), "--trend"], cwd=root,
                                  stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True) as proc:
                for step in (1, 2):
                    if step == 2:
                        (root / "big/large").write_bytes(b"x" * 8)
                        (root / "tiny/0").unlink()
                        (root / "steady/new").write_bytes(b"x" * 100)
                    sizes = {}
                    def collect(path, stat):
                        sizes[str(path)] = stat.st_size
                    old = CDrive.collect(tmp, collect)
                    points, changes = engine.history("same", step, sizes, Path(history))
                    proc.stdin.write("scan\n")
                    proc.stdin.flush()
                    run, ranking = json.loads(proc.stdout.readline())
                    expected = sorted([(Path(p).name, size, count) for p, size, count, *_ in old["rows"]
                                       if Path(p).parent == root], key=lambda v: -v[1])
                    assert [(r["name"].rstrip("\\"), r["bytes"], r["files"]) for r in ranking] == expected
                    assert len(expected) == 3 and len(points) == step
                    change = run["change"]
                    if step == 1:
                        assert change is None and not changes
                    else:
                        assert [i[1] for i in changes] == [-4088, 100, -1]
                        assert change["delta"] == sum(i[1] for i in changes) == -3989
                        assert [change[k] for k in ("added", "removed", "resized")] == [1, 1, 1]
                assert proc.wait(timeout=15) == 0
            print("trend", root.drive, "three ranks matched twice; no initial baseline; +1 -1 resized=1 delta=-3989")


def daily():
    from witchup_vault import CDrive, engine
    with tempfile.TemporaryDirectory(prefix="probe057-") as tmp:
        root = Path(tmp)
        nested = root / "many" / "nested"
        nested.mkdir(parents=True)
        for i in range(64):
            (nested / str(i)).write_bytes(bytes([i]))
        mib = 1024**2
        for name, size in (("one big", 26*mib), ("below", 16*mib-1),
                           ("at", 16*mib), ("above", 16*mib+1)):
            data = b"x"*size
            (nested / name).write_bytes(data)
            if name != "one big":
                (root / name).write_bytes(data)
                with (root / (name+" different")).open("wb") as out:
                    out.write(data)
                    out.seek(size//2)
                    out.write(b"y")
        all_sizes, standard = engine.Duplicates(0), engine.Duplicates()
        def add(path, stat):
            all_sizes.add(path, stat)
            standard.add(path, stat)
        def matches(index):
            return sorted(str(Path(p).relative_to(root)) for _, _, group in index.finish() for p in group)
        try:
            old = CDrive.collect(tmp, add)
            expected = matches(all_sizes)
            default = matches(standard)
        finally:
            all_sizes.close()
            standard.close()
        assert len(expected)==6 and len(default)==4 and all("different" not in p for p in expected)
        totals = {Path(p): (n, count) for p,n,count,*_ in old["rows"]}
        result = subprocess.check_output([SCAN.with_name("compare.exe"), "--daily"], cwd=root)
        off, on = map(json.loads, result.splitlines())
        assert off[1:3] == [[], []] and on[1:3] == [expected, default]
        for levels, _, _, second, filtered in [off, on]:
            assert (second, filtered) == (24, 1)
            for parent, level in zip([root, nested.parent, nested], levels, strict=True):
                assert (sum(r[1] for r in level), sum(r[2] for r in level)) == totals[parent]
                for name, size, count, total in level:
                    assert total == totals[parent][0]
                    if name:
                        assert (size, count) == totals[parent / name]
        print("daily V06-08 V13 levels=3 files=74 page2=24 narrowed=1 legacy16=4 legacyAll=6 desktopOff=0 desktopOn=6 desktop16=4")


def profile():
    from witchup_vault import CDrive
    import time, hashlib
    class Counters(ctypes.Structure):
        _fields_ = [("size",ctypes.c_uint32), ("faults",ctypes.c_uint32),
                    ("peak",ctypes.c_size_t), ("working",ctypes.c_size_t),
                    ("other",ctypes.c_size_t*6)]
    with tempfile.TemporaryDirectory(prefix="probe057-") as temp:
        root=Path(temp)
        for i in range(512):
            (root/str(i)).write_bytes(i.to_bytes(4,"little")*16384)
        for trial in range(3):
            for mode in ("meta","hash"):
                samples=[]
                def observe(path,stats):
                    if mode=="hash":
                        with open(path,"rb") as f:
                            hashlib.file_digest(f,"sha256")
                    samples.append(time.perf_counter())
                start=time.perf_counter()
                old=CDrive.collect(str(root),observe)
                duration=time.perf_counter()-start
                assert old["summary"][:2]==[33554432,512] and len(samples)==512
                mem=Counters()
                ok=kernel.K32GetProcessMemoryInfo(ctypes.c_void_p(-1),ctypes.byref(mem),ctypes.sizeof(mem))
                assert ok
                print(f"legacy {trial} {mode} scan_ms={duration*1000:.2f} files_s={512/duration:.1f} end_ws_mib={mem.working/1048576:.2f}",flush=True)
            subprocess.run([SCAN.with_name("profile.exe")],cwd=root,check=True)

def main(repo):
    with tempfile.TemporaryDirectory() as dist:
        package=Path(dist)/"witchup_vault"
        package.mkdir()
        (package/"__init__.py").touch()
        for module in ("CDrive","DiskCare","advice","engine","locking","ops","lifecycle","projects"):
            source=subprocess.check_output(["git","-C",repo,"show",f"{REV}:witchup_vault/{module}.py"])
            (package/f"{module}.py").write_bytes(source)
        sys.path.insert(0,dist)
        if "--profile" in sys.argv:
            profile()
            return
        if "--rules" in sys.argv:
            temp_rules()
            return
        if "--daily" in sys.argv:
            temp_rules()
            trend()
            daily()
            advice()
            parity_hold_lifecycle()
            cleanup()
            legacy_dependency_plan(package)
            legacy_dependency_preview(package)
            legacy_cache_switch(package)
            finished_estimate()
            return
        for base in [None,Path("target").resolve()]:
            extended = "\\\\?\\" + str(base or tempfile.gettempdir())
            with tempfile.TemporaryDirectory(prefix="probe057-",dir=extended) as tmp:
                root=Path(tmp)
                offline=sample(root)
                try:
                    old=legacy(root)
                    new,_=run(root)
                    print("AV01",root.drive,old,{k:v for k,v in new.items() if k!="accesses"})
                    assert {k:new[k] for k in old}==old
                    if "--desktop" in sys.argv:
                        desktop(root,old,new["standard"])
                finally:
                    kernel.SetFileAttributesW(str(offline),128)

def privacy():
    with tempfile.TemporaryDirectory(prefix="probe057-") as tmp:
        root=Path(tmp)
        marker=uuid.uuid4().hex
        for directory in (".CoDeX/sessions","private"):
            folder=root/directory
            folder.mkdir(parents=True)
            (folder/marker).write_text(marker)
        subprocess.run(["cmd.exe","/d","/c","mklink","/J","alias","private"],cwd=root,capture_output=True,check=True)
        for i in range(2):
            (root/"visible").write_text(str(i))
            result,output=run(root)
            assert result["accesses"]==["","visible"] and marker.encode() not in output
            assert result["skips"]=={"excluded":2,"reparse":1}
        print("AV02 fresh and repeat",result)

if __name__=="__main__":
    main(sys.argv[1])
    if "--profile" not in sys.argv:
        privacy()
