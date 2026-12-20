"""T-V47–49. No personal files, processes, model invocation or persistent settings."""
import json
from pathlib import Path
import sys
from types import SimpleNamespace
from unittest.mock import patch

sys.path.insert(0, str(Path(sys.argv[1]).resolve()))
from witchup_vault import core, controls, services

settings = {}
path = r"D:\private-marker\sample.gguf"
seen = set()
with patch.object(services.o, "pref", settings.get), \
     patch.object(services.o, "setting", settings.__setitem__):
    for at, active in [(1, True), (2, True), (3, False), (4, True), (8, True),
                       (9, None), (10, True), (24, True), (25, True)]:
        def opened():
            if active is None:
                raise PermissionError()
            return [SimpleNamespace(path=path)] if active and at != 4 else []

        def mapped():
            return [SimpleNamespace(path=path)] if at == 4 else []

        proc = SimpleNamespace(pid=0xEEEEEEEE, info={"name": "python", "exe": None},
                               open_files=opened, memory_maps=mapped)
        if at == 25:
            seen = set()
        with patch.object(services.psutil, "process_iter", return_value=[proc]), \
             patch.object(services.time, "time", return_value=at):
            seen, denied = services.observe([{"path": path}], seen)
        assert denied == int(active is None)
        item = next(iter(settings["usage"].values()))
        assert item["last"] == {3: 2, 9: 8}.get(at, at)
assert item == dict(first=1, last=25, count=4)
print("legacy first/last 1/25 count 4 including denial recovery and restart")

source = dict(disks=[dict(root=path, summary=[42, 3, 0, 0, 0, 0, 0, 1],
                          free=0, rows=[[path, "private-content"] + [None]*8])],
              jobs=[], dupes=[])
stats = core.stats(source)
assert stats["扫描"] == [dict(盘符="D:", 文件=3, 逻辑GiB=0, 读取失败=1, 空闲GiB=0)]
assert "private" not in json.dumps(stats)
for port, response in [(11434, {"response": "ok"}),
                       (8080, {"choices": [{"message": {"content": "ok"}}]})]:
    listing = {"models": [{"name": "demo"}]}
    with patch.object(controls, "rpc", side_effect=[listing, response]) as rpc:
        assert controls.infer(stats, str(port)).endswith("ok")
        request = rpc.call_args.args[2]
        prompt = request["prompt"] if port == 11434 else request["messages"][0]["content"]
        assert prompt.endswith(json.dumps(stats, ensure_ascii=False))
        assert "private" not in prompt
    with patch.object(controls, "rpc", side_effect=OSError("offline")):
        try:
            controls.infer(stats, str(port))
        except RuntimeError as err:
            assert "本地模型不可用" in str(err)
        else:
            raise AssertionError("offline accepted")
print("legacy 3 files, 42 bytes rounded to zero GiB, one error. Two local transports success/offline")
