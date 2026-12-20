"""Replay old Docker UI data and decisions on a disposable in-memory engine."""
import ast
import json
import re
import subprocess
import sys
from unittest.mock import Mock

REV = "96d49c787e21f0d4d57f4f21fabd0e477ac00d46"
tree = ast.parse(subprocess.check_output(
    ["git", "-C", sys.argv[1], "show", f"{REV}:witchup_vault/services.py"]
))
tree.body = [n for n in tree.body if isinstance(n, ast.FunctionDef)
             and n.name in {"docker_rows", "docker_remove", "docker_build"}]
volumes = {"generated": True}
cache = {719, 721}
changed = []


def docker(*args):
    if args[-2:] == ("--format", "{{json .}}"):
        return {
            "ps": json.dumps(dict(ID="a"*64, Names="busy", State="running", Size="45MB")),
            "image": "",
            "volume": json.dumps(dict(Name="generated", Driver="local")) if volumes else "",
        }[args[0]]
    if args == ("system", "df"):
        return "Build Cache 2 10MB 10MB"
    if args == ("ps", "-aq", "--filter", "volume=generated"):
        return "busy" if volumes["generated"] else ""
    if args == ("builder", "prune", "--filter", "until=720h", "--force"):
        cache.difference_update({age for age in cache if age > 720})
    elif args == ("volume", "rm", "generated"):
        assert not volumes.pop("generated")
    else:
        raise AssertionError("unexpected command")
    changed.append(args[0])
    return "ok"


scope = dict(docker=docker, o=Mock(), json=json, re=re)
exec(compile(tree, "services", "exec"), scope)
rows, sizes = scope["docker_rows"]()
assert len(rows) == 2 and rows[0][3] == "45MB" and "10MB" in sizes
for item in rows:
    try:
        scope["docker_remove"](item)
    except ValueError:
        pass
    else:
        raise AssertionError("protected resource")
assert not changed
scope["docker_build"]()
assert cache == {719} and volumes == {"generated": True}
volumes["generated"] = False
scope["docker_remove"](rows[1])
assert changed == ["builder", "volume"] and not volumes
print("PASS pinned legacy Docker rows/size, running and referenced, 719/721, detached removal")
