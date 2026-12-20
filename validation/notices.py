"""Generate a local review packet from actual Windows artifacts, never a release approval."""
from pathlib import Path
import argparse
import hashlib
import json
import re
import subprocess
import tomllib

ROOT = Path(__file__).resolve().parents[1]
UI = ROOT / "desktop/ui"
OUT = ROOT / "target/attribution"


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def read(path):
    return json.loads(path.read_bytes())


def notices(folder):
    result = {}
    for entry in sorted(folder.iterdir()):
        if entry.is_file() and entry.name.upper().startswith(("LICENSE", "LICENCE", "COPYING", "NOTICE", "COPYRIGHT", "UNLICENSE")):
            if entry.is_symlink() or entry.stat().st_size > 512 * 1024:
                raise ValueError("unreviewed notice")
            result[entry.name] = entry.read_text("utf8")
    return result


def supplemental(row, folder):
    rev = row["revision"]
    if rev == "0a81fd6928ea3b33c8cd484aa4575d50ffb98012" and row["license"] == "BSD-3-Clause":
        name = "alloc-stdlib.BSD-3-Clause.txt"
        digest = "c0c56f26d9c051cac4d200c34c84e7ae9aaa853e01a982a1df08b09931e518ae"
    elif rev in {"edc2caf886175ccaebe86078c9cfe1ae2a187328",
                 "dffa41a8a46d3f5565eefbff2de57d38d399f158"} and row["license"] == "MIT":
        name = "webview2-rs.MIT.txt"
        digest = "0dcf41516e608bbcb6cdc5229feb7b86fe4a643b85e7df251133c93408fdac73"
    elif rev == "34d25f741765a0bdb894f8271852e633299352d8" and row["license"] == "MPL-2.0":
        if sha(folder / "lib.rs") != "d54c6e13e9e952dac17d209171df8657e3cae93beaddace4906150cdec8d02e9":
            raise ValueError("review selectors header")
        row["supplement"] = "selectors/lib.rs header and matching MPL text from locked cssparser 0.38.0"
        body = (folder.parent / "cssparser-0.38.0/LICENSE").read_text("utf8")
        if hashlib.sha256(body.encode()).hexdigest() != "fab3dd6bdab226f1c08630b1dd917e11fcb4ec5e1e020e2c16f83a0a13863e85":
            raise ValueError("review MPL text")
        header = (folder / "lib.rs").read_text("utf8").split("*/", 1)[0] + "*/\n"
        return {"MPL-2.0": header + body}
    else:
        return {}
    body = (ROOT / "desktop/core/notices" / name).read_text("utf8")
    if hashlib.sha256(body.encode()).hexdigest() != digest:
        raise ValueError("changed supplemental notice")
    row["supplement"] = f"{row['repository']}/blob/{rev}/LICENSE"
    return {name: body}


def rust(release):
    locked = tomllib.loads((ROOT / "Cargo.lock").read_text("utf8"))
    pins = {(p["name"], p["version"], p.get("source")): p for p in locked["package"]}
    cmd = ["cargo", "build", "--locked", "--offline", "--message-format=json"]
    if release:
        cmd.append("--release")
    # Keep worker feature resolution independent. A combined workspace build can
    # replace the executable after the shell's build script has read its digest.
    output = b"".join(subprocess.check_output(cmd + ["-p", name], cwd=ROOT)
                      for name in ("witchup-file-worker", "witchup-desktop"))
    rows, binaries = {}, {}
    worker_pin = None
    for line in output.splitlines():
        msg = json.loads(line)
        if msg["reason"] == "build-script-executed" and "witchup-desktop" in msg["package_id"]:
            source = (Path(msg["out_dir"]) / "worker.rs").read_text("utf8")
            match = re.search(r"const PIN: .*? = Some\(\[([0-9, ]+)\]\);", source)
            if match:
                worker_pin = bytes(map(int, match.group(1).split(","))).hex()
        if msg["reason"] != "compiler-artifact":
            continue
        path = Path(msg["manifest_path"])
        manifest = tomllib.loads(path.read_text("utf8"))["package"]
        name, version = manifest["name"], manifest["version"]
        identity = msg["package_id"]
        if identity.startswith("path+"):
            if not path.resolve().is_relative_to(ROOT / "desktop"):
                raise ValueError("unexpected path dependency")
            if msg["executable"] and "bin" in msg["target"]["kind"]:
                binaries[name] = sha(Path(msg["executable"]))
            continue
        source = identity.split("#")[0]
        entry = pins[name, version, source]
        if source != "registry+https://github.com/rust-lang/crates.io-index":
            raise ValueError("review non-registry package")
        package = path.parent
        cached = package.parents[2] / "cache" / package.parent.name / (package.name + ".crate")
        if sha(cached) != entry["checksum"]:
            raise ValueError("crate checksum mismatch: " + name)
        key = f"cargo {name} {version}"
        if key not in rows:
            vcs = package / ".cargo_vcs_info.json"
            info = read(vcs) if vcs.exists() else {}
            rows[key] = dict(license=manifest.get("license"), repository=manifest.get("repository"),
                             revision=info.get("git", {}).get("sha1"), path=info.get("path_in_vcs"),
                             checksum=entry["checksum"], notices=notices(package), artifacts=[])
            row = rows[key]
            if not row["notices"]:
                row["notices"] = supplemental(row, package)
            if not row["revision"]:
                body = (package / "src/lib.rs").read_bytes()
                row["lib_blob"] = hashlib.sha1(f"blob {len(body)}\0".encode() + body).hexdigest()
        record = dict(kinds=msg["target"]["kind"], features=sorted(msg["features"]))
        if record not in rows[key]["artifacts"]:
            rows[key]["artifacts"].append(record)
    if set(binaries) != {"witchup-desktop", "witchup-file-worker"}:
        raise ValueError("both binaries required")
    if binaries["witchup-file-worker"] != worker_pin:
        raise ValueError("the shell does not pin the worker it would launch")
    return rows, binaries


def web():
    result = json.loads(subprocess.check_output(["node", "validation/bundles.mjs"], cwd=ROOT))
    lock = read(UI / "package-lock.json")["packages"]
    rows = {}
    actual = {f.relative_to(UI / "dist").as_posix() for f in (UI / "dist").rglob("*") if f.is_file()}
    if actual != set(result["assets"]):
        raise ValueError("unaccounted UI distribution file")
    direct = {"node_modules/" + n for n in read(UI / "package.json")["dependencies"]}
    for path in sorted(set(result["packages"]) | direct):
        folder = UI / path
        if not folder.resolve().is_relative_to(UI / "node_modules"):
            raise ValueError("unexpected npm package location")
        meta = read(folder / "package.json")
        entry = lock[path]
        name, version = meta["name"], meta["version"]
        if not path.endswith("node_modules/" + name) or entry["version"] != version or not entry["integrity"]:
            raise ValueError("package-lock mismatch: " + name)
        if entry.get("license", meta.get("license")) != meta.get("license"):
            raise ValueError("license metadata changed: " + name)
        rows[f"npm {name} {version}"] = dict(license=meta.get("license"),
            repository=meta.get("repository"), revision=meta.get("gitHead"),
            integrity=entry["integrity"], rendered=path in result["packages"], notices=notices(folder))
    return rows, result["assets"]


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--release", action="store_true")
    args = parser.parse_args()
    packages, binaries = rust(args.release)
    frontend, assets = web()
    packages.update(frontend)
    origin = ROOT / "desktop/core/THIRD_PARTY.md"
    text = origin.read_text("utf8")
    adapted = re.findall(r"https://github.com/gelenmedya/rustyfiles/blob/([a-f0-9]{40})/(crates/rf-win/src/\w+\.rs)", text)
    if len(adapted) != 2 or len({rev for rev, _ in adapted}) != 1 or "Copyright" not in text:
        raise ValueError("missing upstream attribution")
    packet = dict(profile="release" if args.release else "dev", binaries=binaries, assets=assets,
                  locks={n: sha(ROOT / n) for n in ["Cargo.lock", "desktop/ui/package-lock.json"]},
                  adapted=adapted, listing=sha(ROOT / "desktop/core/src/listing.rs"),
                  packages={}, missing=[], no_revision=[], no_license=[])
    references = read(ROOT / "validation/source-references.json")
    packet["supplements"] = []
    packet["tag_only"] = []
    chunks = [text]
    for key, row in sorted(packages.items()):
        files = row.pop("notices")
        if not files:
            packet["missing"].append(key)
        if not row.get("license"):
            packet["no_license"].append(key)
        if "supplement" in row:
            packet["supplements"].append(key)
        ref = references.get(key)
        if ref and not row.get("revision"):
            if not re.fullmatch("[0-9a-f]{40}", ref["ref"]):
                raise ValueError("invalid pinned reference")
            if key.startswith("cargo "):
                if row["lib_blob"] != ref["sha"]:
                    raise ValueError("unmatched upstream source: " + key)
                row["revision"] = ref["ref"]
                row["source_check"] = "src/lib.rs identical"
            else:
                row["release_reference"] = ref
                if ref["version"] != key.split()[-1]:
                    packet["tag_only"].append(key)
        if not row.get("revision"):
            packet["no_revision"].append(key)
        row["texts"] = {}
        for file, body in files.items():
            row["texts"][file] = hashlib.sha256(body.encode()).hexdigest()
            chunks.append(f"\n--- {key} / {file} ---\n{body}")
        packet["packages"][key] = row
    out = OUT / packet["profile"]
    out.mkdir(parents=True, exist_ok=True)
    (out / "NOTICES.txt").write_text("\n".join(chunks), "utf8", newline="\n")
    (out / "inventory.json").write_text(json.dumps(packet, sort_keys=True, indent=2), "utf8")
    print("review only", packet["profile"], "Rust", len(packages) - len(frontend), "npm", len(frontend),
          "rendered", sum(row["rendered"] for row in frontend.values()),
          "no packaged notice", len(packet["missing"]), "no revision", len(packet["no_revision"]),
          "missing license field", len(packet["no_license"]), "supplements", len(packet["supplements"]),
          "tag version differs", len(packet["tag_only"]))


if __name__ == "__main__":
    main()
