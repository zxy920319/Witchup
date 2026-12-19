"""Only generated, isolated Git fixtures can be moved or removed here."""
import shutil
import ctypes, hashlib, os, subprocess, tempfile
from pathlib import Path

def git(root,*args):
    return subprocess.check_output(["git","-C",root,"-c","user.name=Fixture",
        "-c","user.email=test@example.invalid","-c","commit.gpgsign=false",
        "-c","core.hooksPath=NUL", *args],text=True,stderr=subprocess.STDOUT if "--dry-run" in args else subprocess.PIPE).strip()

def digest(path):
    return hashlib.sha256(path.read_bytes()).digest()

def preview(tree):
    files={}
    for folder,dirs,names in os.walk(tree):
        for d in dirs[:]:
            p=Path(folder)/d
            if p.is_junction() or p.is_symlink():
                raise ValueError("unverified reparse point")
            if d==".git":
                dirs.remove(d)
        for name in names:
            p=Path(folder)/name
            if p.is_symlink():
                raise ValueError("unverified link")
            files[p.relative_to(tree)]=(p.stat().st_ino,digest(p))
    return git(tree,"rev-parse","HEAD"),git(tree,"branch","--show-current"),files

def eligible(tree,snapshot):
    try:
        meta=Path(git(tree,"rev-parse","--absolute-git-dir"))
        if (meta/"locked").exists() or (meta/"index.lock").exists():
            return False
        head,branch,files=preview(tree)
        return bool(branch and branch!="main" and (head,branch,files)==snapshot
            and not git(tree,"status","--porcelain","--ignored")
            and not any(s.startswith("160000 ") for s in git(tree,"ls-files","--stage").splitlines())
            and not git(tree,"rev-list","main..HEAD"))
    except (OSError,ValueError,subprocess.CalledProcessError):
        return False

def lifecycle(root, other):
    # This fixture has two known files, no pre-existing registration or clients.
    source = root.parent/"owned"
    target = other/"moved"
    branch = "owned"
    git(root,"worktree","add","-b",branch,str(source),"main")
    old = preview(source)
    admin = Path(git(source,"rev-parse","--absolute-git-dir"))
    original = source/".git"
    parked = source/".git.saved"
    def verified(tree):
        head,name,files = preview(tree)
        assert (head,name)==old[:2] and eligible(tree,(head,name,files))
        assert set(files)==set(old[2])=={Path(".git"),Path(".gitignore"),Path("payload")}
        assert all(files[p][1]==old[2][p][1] for p in files if p.name!=".git")
        assert Path(git(tree,"rev-parse","--show-toplevel")).samefile(tree)
        assert Path(git(tree,"rev-parse","--absolute-git-dir")).samefile(admin)
        assert Path((admin/"gitdir").read_text().strip()).samefile(tree/".git")
    verified(source)
    assert source.drive!=target.drive
    shutil.copytree(source,target)
    for fault in ("parked","repaired",None):
        assert eligible(source,old)
        assert all(digest(target/p)==d for p,(_,d) in old[2].items())
        original.rename(parked)
        if fault!="parked":
            git(root,"worktree","repair",str(target))
            verified(target)
        if fault:
            parked.rename(original)
            git(root,"worktree","repair",str(source))
            verified(source)
    assert not original.exists()
    # Independent recovery path, including a real restore before removal.
    backup = other/"backup.bundle"
    git(root,"bundle","create",str(backup),"refs/heads/"+branch)
    git(root,"bundle","verify",str(backup))
    git(other,"clone","--branch",branch,str(backup),"restored")
    restored=other/"restored"
    assert git(restored,"rev-parse","HEAD")==old[0]
    assert all(digest(restored/p)==d for p,(_,d) in old[2].items() if p.name!=".git")
    before=git(root,"worktree","list","--porcelain").split("\n\n")
    snap=preview(target)
    (target/".env").write_text("fixture")
    assert not eligible(target,snap)
    (target/".env").rename(other/"retained")
    verified(target)
    assert eligible(target,snap)
    git(root,"worktree","remove",str(target))
    assert not target.exists() and not admin.exists()
    assert git(root,"rev-parse",branch)==old[0]
    assert git(root,"worktree","list","--porcelain").split("\n\n")==[
        row for row in before if "branch refs/heads/owned" not in row]
    admin = root/".git"/"worktrees"/target.name
    git(root,"worktree","add",str(target),branch)
    verified(target)
    print("V55/V60 registration relocated, rollback x2, ignored veto, bundle restored, one removed and re-added")

def exercise(base,other):
    root=base/"main"
    git(base,"init","-b","main","main")
    git(base,"init","--bare","remote.git")
    (root/".gitignore").write_text(".env\n")
    (root/"payload").write_text("only test data")
    git(root,"add",".")
    git(root,"commit","-m","fixture")
    git(root,"push",str(base/"remote.git"),"main")
    assert not eligible(root,preview(root))
    for case in ["merged","unmerged","detached","ignored","late","head","lock","busy","submodule","cross","junction"]:
        tree=base/case
        flags=["--detach"] if case=="detached" else ["-b",case]
        git(root,"worktree","add",*flags,str(tree),"main")
        if case=="ignored":
            (tree/".env").write_text("synthetic")
            assert not git(tree,"status","--porcelain")
        if case=="submodule":
            git(tree,"update-index","--add","--cacheinfo","160000",git(root,"rev-parse","HEAD"),"module")
            git(tree,"commit","-m","gitlink")
        if case=="unmerged":
            git(tree,"commit","--allow-empty","-m","local")
        snap=preview(tree)
        if case=="late": (tree/"new").touch()
        if case=="head": git(tree,"commit","--allow-empty","-m","late")
        if case=="lock": git(root,"worktree","lock",str(tree))
        if case=="junction":
            target=base/"outside"
            target.mkdir()
            # Fixed basenames, no caller-controlled shell arguments.
            subprocess.run(["cmd.exe","/d","/c","mklink","/J","alias",r"..\outside"],cwd=tree,capture_output=True,check=True)
        if case=="busy":
            kernel=ctypes.WinDLL("kernel32",use_last_error=True)
            kernel.CreateFileW.restype=ctypes.c_void_p
            h=kernel.CreateFileW(str(tree/"payload"),0x80000000,0,None,3,128,None)
            assert h!=ctypes.c_void_p(-1).value
            try: assert not eligible(tree,snap)
            finally: kernel.CloseHandle(ctypes.c_void_p(h))
        elif case=="cross":
            assert base.drive!=other.drive
            try: (tree/"payload").rename(other/"never")
            except OSError as err: assert err.winerror==17
            else: raise AssertionError("unexpected cross-volume move")
            assert not (other/"never").exists()
        else:
            assert eligible(tree,snap)==(case=="merged"),case
        for path,(_,sha) in snap[2].items():
            assert digest(tree/path)==sha
        assert git(tree,"branch","--show-current")==snap[1]
    # Move only the generated fixture while testing stale registration preview.
    # An absent checkout may be an offline volume. Never prune on that evidence.
    tree = base/"merged"
    saved = base/"parked"
    previous = preview(tree)
    dry = ("worktree","prune","--dry-run","--verbose","--expire=now")
    assert not git(root,*dry)
    tree.rename(saved)
    try:
        stale = git(root,*dry)
        assert "merged" in stale and "lock" not in stale, stale
        assert git(root,*dry)==stale
    finally:
        saved.rename(tree)
    assert not git(root,*dry) and preview(tree)==previous
    print("V58 stale registration reported twice, recovered before approval, no prune")
    lifecycle(root,other)
    print("AV05 main + 11 worktrees preserved; recovery=in place; reclaimed=0")
if __name__=="__main__":
    for name in list(os.environ):
        if name.startswith("GIT_"):
            del os.environ[name]
    os.environ.update(GIT_CONFIG_NOSYSTEM="1",GIT_CONFIG_GLOBAL=os.devnull,GIT_TERMINAL_PROMPT="0")
    with tempfile.TemporaryDirectory(dir=Path("target").resolve()) as tmp,tempfile.TemporaryDirectory() as other:
        exercise(Path(tmp),Path(other))
