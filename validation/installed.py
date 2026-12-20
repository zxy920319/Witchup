"""Compare only aggregate counts, never emit installed software identifiers."""
import ast
import hashlib
import os
import re
import subprocess
import sys

REV = "96d49c787e21f0d4d57f4f21fabd0e477ac00d46"


def compare(repo):
    body = subprocess.check_output(
        ["git", "-C", repo, "show", f"{REV}:witchup_vault/controls.py"]
    )
    method, = (n for n in ast.parse(body).body
               if isinstance(n, ast.FunctionDef) and n.name == "installed")
    context = {}
    exec(compile(ast.Module([method], []), "legacy installed", "exec"), context)
    baseline = context["installed"]()
    digests = [hashlib.sha256() for _ in range(5)]
    for row in baseline:
        for index, (digest, field) in enumerate(zip(digests, row, strict=True)):
            value = str(field).strip()
            if index == 2 and not re.fullmatch(r'[A-Za-z]:\\[^:"?*|<>]*', value):
                value = ""
            data = value.encode()
            digest.update(len(data).to_bytes(8, "little"))
            digest.update(data)
    expected = ",".join(d.hexdigest() for d in digests)
    current = subprocess.run(
        ["cargo", "test", "--locked", "-p", "witchup-desktop",
         "installed_totals", "--", "--ignored", "--nocapture"],
        capture_output=True, check=True, timeout=180,
        env=dict(os.environ, WITCHUP_TEST_INSTALL_COLUMNS=expected),
    )
    match = re.search(rb"^aggregate (\d+) (\d+) (true|false)\r?$", current.stdout, re.M)
    assert match
    rows, unique, partial = match.groups()
    old = len(baseline)
    fields = re.search(rb"^fields ([01]{5})\r?$", current.stdout, re.M)
    assert fields
    print("name/version/location/publisher/estimate matched", fields[1].decode())
    assert fields[1] == b"11111"
    print("extra source rows", int(rows) - int(unique),
          "unique difference", int(unique) - old, "partial", partial.decode())
    assert old and old == int(unique) and partial == b"false"


if __name__ == "__main__":
    compare(sys.argv[1])
