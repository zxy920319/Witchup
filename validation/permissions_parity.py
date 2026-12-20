"""Legacy authorization decisions on synthetic requests. No tool or Hub access."""
from dataclasses import replace
from pathlib import Path
import sys
import tempfile
from unittest.mock import Mock, patch
from uuid import uuid4

sys.path.insert(0, str(Path(sys.argv[1]).resolve()))
from witchup_vault.device import Project
from witchup_vault import permissions as p


def denied(fn):
    try:
        fn()
    except PermissionError:
        return
    raise AssertionError("grant unexpectedly usable")


with tempfile.TemporaryDirectory() as tmp, patch.object(p.time, "time") as clock:
    root = Path(tmp)
    (root/".git").mkdir()
    project = Project.select(str(uuid4()), root)
    device = Mock(id=str(uuid4()), origin="https://example.invalid", _token=object())
    policy = p.Permissions(device, project, Mock())
    policy.enabled = True
    for action in ("read", "write", "command", "push"):
        for seconds in (None, 0, 300, 900):
            clock.return_value = 100
            req = p.Request(str(uuid4()), device.id, project.key, str(uuid4()), str(uuid4()),
                            "codex", action, "sample", "fixture", 3600)
            denied(lambda: policy.offer(replace(req, expires=100)))
            policy.offer(req)
            policy.decide(req.id, seconds)
            if seconds is None:
                denied(lambda: policy.check(req))
                continue
            denied(lambda: policy.check(replace(req, actor=str(uuid4()))))
            policy.check(req, consume=True)
            denied(lambda: policy.check(req, consume=True))
            if seconds:
                clock.return_value = 99 + seconds
                policy.check(req)
                clock.return_value += 1
                denied(lambda: policy.check(req))
            else:
                policy.revoke(req.id)
                denied(lambda: policy.check(req))
            policy.revoke(req.id)
        assert not policy.grants and not policy.pending
print("legacy four request classes, denial, single use, 300/900 boundaries, changed actor, replay, revocation")

# A dropped reply must leave exactly the same event identities pending after restart.
from witchup_vault.connector import Connector
from witchup_vault.sync import Audit
import threading
from types import SimpleNamespace

with tempfile.TemporaryDirectory() as tmp:
    path = Path(tmp)/"events.sqlite"
    history = Audit(path)
    assert history.reserve(req)
    history.record(req, "finished", req.actor)
    expected = []
    def reply(route, body):
        assert route == "sync"
        events = body["events"]
        assert all(e["execution"] == req.id for e in events)
        ids = [e["event"] for e in events]
        expected.append(ids)
        if len(expected) == 1:
            raise ConnectionError("lost")
        return {"device": device.id, "ack": ids[::-1] if len(expected) == 2 else ids}

    device.post.side_effect = reply
    for attempt in range(2):
        history = Audit(path)
        assert not history.reserve(req)
        try:
            history.exchange(device, policy)
        except ConnectionError:
            assert history.history().count("待同步") == 2
        else:
            raise AssertionError("incorrect ACK accepted")
    history = Audit(path)
    history.exchange(device, policy)
    assert history.history().count("已同步") == 2
    assert not history.reserve(req)
    history.exchange(device, policy)
    assert expected[0] == expected[1] == expected[2] and not expected[3]
    assert len(set(expected[0])) == 2

    # A synthetic process only. No external process handles.
    service = Connector.__new__(Connector)
    service.lock = threading.RLock()
    service.device = device
    service.policy = policy
    service.project = project
    service.scope_file = Path(tmp)/"absent"
    service.sessions, service.hashes = set(), set()
    service.lease = service.directory = None
    service.generation = 1
    service.online_until = float("inf")
    service.state = "online"
    run = service.run = SimpleNamespace(r=req, state="running", answer="", process=Mock(),
        stop=Mock(), control=Mock(), local_paused=False, remote_paused=False)
    run.process.poll.return_value = None
    assert service.dispatch("hub_control", dict(id=str(uuid4()), command="stop"))["code"] == "not_running"
    assert service.dispatch("hub_result", dict(id=str(uuid4())))["code"] == "not_found"
    run.stop.assert_not_called()
    assert service.dispatch("hub_control", dict(id=req.id, command="pause"))["local_paused"]
    service.offline()
    assert not service.status()["online"]
    assert service.dispatch("hub_control", dict(id=req.id, command="resume"))["code"] == "offline"
    run.stop.assert_called_once()
    run.process.poll.return_value = 0
    run.state, run.answer = "finished", "synthetic"
    assert service.dispatch("hub_result", dict(id=req.id))["answer"] == "synthetic"
    with patch.object(p.time, "time", return_value=100), \
         patch.object(p.Project, "select", return_value=project):
        other = replace(req, id=str(uuid4()))
        policy.offer(req)
        policy.offer(other)
        policy.decide(other.id, 0)
        policy.check(other)
        assert not service.dispatch("hub_revoke", {})["enabled"]
        assert not policy.pending and not policy.grants
        denied(lambda: policy.check(other))
print("legacy lost and reordered ACK, duplicate reserve, replay after reopen, offline resume, revoke both")
