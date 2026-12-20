"""Offline interop. Supply the matching Hub checkout and a local PostgreSQL image."""
import os
from pathlib import Path
import subprocess as sp
import sys
import tempfile
import time
import uuid

root = Path(__file__).resolve().parents[1]
env = os.environ.copy()
env.pop("DEEPSEEK_API_KEY", None)
engine = ["docker", "--host", "npipe:////./pipe/docker_engine"]
name = "wu-ledger-" + uuid.uuid4().hex
cargo = ["cargo", "test", "--locked", "-p", "witchup-core", "--test", "hub_reconnect"]


def run(*args, cwd=root, **options):
    return sp.run(args, cwd=cwd, check=True, env=env, **options)


def test(work):
    exchange = work / "exchange"
    exchange.mkdir()
    binary = work / "core.test"
    run(*cargo, "--no-run")
    sp.run(["go", "test", "-c", "-o", binary, "./cmd/core"], check=True,
           cwd=Path(sys.argv[1]).resolve(strict=True),
           env=dict(env, GOOS="linux", GOARCH="amd64", CGO_ENABLED="0"))
    run(*engine, "run", "--pull=never", "--network=none", "--rm", "-d", "--name", name,
        "--mount", f"type=bind,source={exchange},target=/tmp/witchup-exchange",
        "--tmpfs", "/var/lib/postgresql/data", "-e", "POSTGRES_HOST_AUTH_METHOD=trust",
        "postgres:17-alpine3.22")
    try:
        run(*engine, "cp", binary, name + ":/tmp/core.test")
        run(*engine, "exec", name, "chmod", "755", "/tmp/core.test")
        for _ in range(30):
            try:
                run(*engine, "exec", name, "pg_isready", "-h", "127.0.0.1", "-U", "postgres")
                break
            except sp.CalledProcessError:
                time.sleep(1)
        else:
            raise TimeoutError("database unavailable")
        command = [*engine, "exec", "-e", "WITCHUP_TEST_LEDGER=1", "-e",
                   "WITCHUP_TEST_POSTGRES=postgres://postgres@127.0.0.1/postgres?sslmode=disable",
                   name, "/tmp/core.test", "-test.run", "^TestDeviceTicketMatrix$",
                   "-test.v", "-test.timeout=150s"]
        env["WITCHUP_TEST_EXCHANGE"] = str(exchange)
        with sp.Popen(command, env=env) as hub:
            try:
                run(*cargo, "--", "--ignored", "--nocapture", timeout=140)
                if hub.wait(timeout=60) or not (exchange / "verified").is_file():
                    raise RuntimeError("incomplete interop")
            finally:
                if hub.poll() is None:
                    hub.terminate()
    finally:
        run(*engine, "stop", name)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(dir=root / "target") as temp:
        test(Path(temp))
