"""V04. Deny only listing of a freshly created test directory, then restore it."""
from pathlib import Path
import json
import os
import subprocess
import sys
import tempfile
import win32api
import win32security as sec

sys.path.insert(0, str(Path(sys.argv[1]).resolve()))
from witchup_vault import CDrive

probe = Path("target/debug/examples/compare.exe").resolve(strict=True)


def check(root, locked):
    seen = []
    summary = CDrive.collect(str(root), lambda p, _: seen.append(str(Path(p).relative_to(root))))["summary"]
    result, paths = json.loads(subprocess.check_output([probe, "--acl"], cwd=root))
    expected = ["visible"] if locked else ["visible", r"closed\another"]
    assert sorted(seen) == sorted(paths) == sorted(expected), (seen, paths)
    counts = (summary[0], summary[1], summary[7], summary[8])
    assert counts == (result["bytes"], result["files"], result["errors"], result["links"] + result["excluded"])
    assert counts == ((5, 1, 1, 2) if locked else (12, 2, 0, 2))
    assert result["links"] == result["excluded"] == 1
    assert result["status"] == ("partial" if locked else "complete")
    print(root.drive, "locked", locked, "bytes files errors skipped", counts, result["status"])


with tempfile.TemporaryDirectory(prefix="vault-acl-") as base:
    outside = Path(base) / "outside"
    outside.mkdir()
    (outside / "sentinel").write_bytes(b"not authorized")
    root = Path(base) / "probe057-mixed"
    root.mkdir()
    (root / "visible").write_bytes(b"12345")
    hold = root / ".disksense-hold"
    hold.mkdir()
    (hold / "other").write_bytes(b"hold")
    closed = root / "closed"
    closed.mkdir()
    (closed / "another").write_bytes(b"1234567")
    subprocess.run(["cmd.exe", "/d", "/c", "mklink", "/J", "alias", str(outside)],
                   cwd=root, check=True, capture_output=True)
    flag = sec.DACL_SECURITY_INFORMATION
    original = sec.GetFileSecurity(str(closed), flag)
    changed = sec.GetFileSecurity(str(closed), flag)
    acl = changed.GetSecurityDescriptorDacl()
    token = sec.OpenProcessToken(win32api.GetCurrentProcess(), 8)
    user = sec.GetTokenInformation(token, sec.TokenUser)[0]
    acl.AddAccessDeniedAce(sec.ACL_REVISION, 1, user)  # FILE_LIST_DIRECTORY
    changed.SetSecurityDescriptorDacl(True, acl, False)
    try:
        sec.SetFileSecurity(str(closed), flag, changed)
        try:
            os.listdir(closed)
        except PermissionError:
            pass
        else:
            raise AssertionError("expected actual access denial")
        check(root, True)
    finally:
        sec.SetFileSecurity(str(closed), flag, original)
    check(root, False)
    assert (outside / "sentinel").read_bytes() == b"not authorized"
