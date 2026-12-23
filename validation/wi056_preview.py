"""Synthetic Git integration tests. Only fixtures write to temporary repos."""
import hashlib
import json
import os
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
import subprocess
import sys
import tempfile

EXE = Path(sys.argv[1]).resolve()
ENV = {k:v for k,v in os.environ.items() if not k.startswith("GIT_")}
ENV.update(GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL=os.devnull,
           GIT_TERMINAL_PROMPT="0", GIT_ALLOW_PROTOCOL="")

def git(d, *args):
    return subprocess.check_output(
        ["git","-c","user.name=Fixture","-c","user.email=test@example.invalid",
         "-c","core.hooksPath=","-c","commit.gpgsign=false",*args],
        cwd=d,env=ENV,stderr=subprocess.PIPE).strip()

def snapshot(root):
    return {f.relative_to(root): (f.stat().st_mtime_ns, hashlib.sha256(f.read_bytes()).digest())
            for f in root.rglob("*") if f.is_file()}

def scan(root, d, branch, prior=None, scope=None):
    before = snapshot(root)
    args = [EXE,d,branch,scope or root] + ([prior] if prior else [])
    result = json.loads(subprocess.check_output(args,env=ENV))
    assert snapshot(root) == before, "preview changed fixture"
    first, row = result["rows"]
    assert first["reason"] == "primary" and row["action"] == "keep"
    assert row["usage"] == "unknown"
    return result,row

def commit(d,name):
    (d/name).write_text(name,encoding="utf-8")
    git(d,"add",name)
    git(d,"commit","-qm",name)

def run(test):
    branch,case,expected=test
    with tempfile.TemporaryDirectory(prefix="wi056-") as tmp:
        root=Path(tmp)
        d=root/"repo"
        w=root/"work tree"
        d.mkdir()
        git(d,"init","-q","-b",branch)
        commit(d,"base")
        git(d,"worktree","add","-qb","feature/login",str(w))
        if case not in ("new","idle"):
            commit(w,"feature")
        if case in ("merge","squash","rebase","idle","equivalent","squash-extra","squash-revert"):
            commit(d,"other")
        if case in ("squash","squash-extra","squash-revert"):
            commit(w,"second")
        prior=root/"previous.json"
        if case in ("ff","merge","reverted","reuse","same-name","no-log"):
            pre, r=scan(root,d,branch)
            assert r["reason"]=="not-integrated",r
            prior.write_text(json.dumps(pre),encoding="utf-8")
        if case in ("squash","squash-extra","squash-revert"):
            git(d,"merge","--squash","feature/login")
            git(d,"commit","-qm","combined")
            if case=="squash-extra":
                commit(w,"after")
            if case=="squash-revert":
                git(d,"revert","--no-edit","HEAD")
        elif case=="equivalent":
            (d/"feature").write_bytes((w/"feature").read_bytes())
            git(d,"add","feature")
            git(d,"commit","-qm","independent recreation")
        elif case=="rebase":
            git(d,"branch","copy","feature/login")
            git(d,"rebase",branch,"copy")
            git(d,"switch",branch)
            git(d,"merge","--ff-only","copy")
        elif case not in ("new","idle","unmerged"):
            git(d,"merge","--no-edit","--no-ff" if case=="merge" else "--ff-only","feature/login")
        if case in ("dirty","staged","hidden"):
            if case=="hidden":
                git(w,"update-index","--assume-unchanged","feature")
            (w/"feature").write_text("changed")
            if case=="staged":
                git(w,"add","feature")
        if case in ("ignored","untracked"):
            if case=="ignored":
                (d/".git/info/exclude").write_text(".env\n")
            (w/".env").write_text("fixture")
        if case=="locked":
            git(d,"worktree","lock",str(w))
        if case=="detached":
            git(w,"switch","--detach")
        if case=="reverted":
            git(d,"revert","--no-edit","HEAD")
        if case=="extra":
            commit(w,"after")
        if case in ("same-name","reopened"):
            git(d,"worktree","move",str(w),str(root/"old"))
            git(root/"old","switch","--detach")
            git(d,"worktree","add",str(w),"feature/login")
            if case=="same-name":
                git(d,"reflog","expire","--expire=now","--all")
            before=snapshot(root)
            args=[EXE,d,branch,root]
            if prior.exists():
                args.append(prior)
            data=json.loads(subprocess.check_output(args,env=ENV))
            assert before==snapshot(root)
            row=next(x for x in data["rows"] if x["branch"]=="refs/heads/feature/login")
        elif case=="reuse":
            git(d,"worktree","move",str(w),str(root/"old"))
            git(d,"worktree","add","-qb","new-branch",str(w))
            git(d,"worktree","move",str(root/"old"),str(root/"away"))
            # Two linked trees now exist. Keep both and check replacement separately.
            before=snapshot(root)
            data=json.loads(subprocess.check_output([EXE,d,branch,root,prior],env=ENV))
            assert before==snapshot(root)
            row=next(x for x in data["rows"] if x["branch"]=="refs/heads/new-branch")
        else:
            if case in ("no-log","cold-no-log"):
                git(d,"reflog","expire","--expire=now","--all")
            _,row=scan(root,d,branch,prior if prior.exists() else None,d if case=="outside" else None)
            if case in ("ff","merge"):
                assert row.get("proof")=="local-merge-record" and row["landing"]>0,row
                _,cold=scan(root,d,branch)
                assert cold["reason"]=="git-candidate" and cold["proof"]=="local-merge-record",cold
        if case=="no-log":
            assert row.get("proof")=="observed-transition",row
        assert row["reason"]==expected,(test,row)
        assert row["gate"]==("usage-unverified" if expected=="git-candidate" else "git-hold")
        assert row["action"]=="keep"
        return [branch,case,row["reason"],row.get("proof","-")]

cases=[(b,k,"git-candidate") for b in ("main","master","develop","release/next") for k in ("ff","merge")]
for k,v in {
    "new":"contained-no-work-proof","idle":"contained-no-work-proof",
    "equivalent":"content-equivalent-review","squash-extra":"not-integrated","squash-revert":"not-integrated",
    "dirty":"local-changes","staged":"local-changes","untracked":"local-changes",
    "ignored":"ignored-content","hidden":"hidden-index-entry","locked":"locked",
    "unmerged":"not-integrated","extra":"not-integrated","detached":"detached",
    "reverted":"landed-paths-changed","squash":"git-candidate",
    "rebase":"git-candidate","reuse":"contained-no-work-proof",
    "no-log":"git-candidate","cold-no-log":"contained-no-work-proof","outside":"outside-scope",
    "same-name":"contained-no-work-proof","reopened":"contained-no-work-proof"
}.items():
    cases.append(("develop",k,v))
with ThreadPoolExecutor(max_workers=5) as pool:
    results=list(pool.map(run,cases))
print(json.dumps(results,indent=2))
