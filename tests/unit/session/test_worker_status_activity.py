"""A worker's activity read: what counts as work, and when the work is unknown."""

from hashlib import sha256
import os
import sqlite3

import pytest

from slopmeister.session import worker_status_activity as activity
from slopmeister.session import worker_status_progress as monitor
from slopmeister.session import worker_status_read as status
from tests.unit.session.test_worker_status import NOW as CLOCK
from tests.unit.session.test_worker_status import A, observation

NOW = 100 * 60_000
STAMP = b"HEAD@{90}"


@pytest.mark.parametrize(
    ("case", "expected"),
    [
        ("no commits", {"notesAt": None, "workAt": None}),
        ("inventory", None),
        ("missing", None),
        ("timeout", None),
    ],
)
def test_a_failed_activity_read_is_unread_not_empty(monkeypatch, tmp_path, case, expected):
    """Bug: a removed folder, a timed-out Git read or a failed file inventory looked like a read
    with no dated work, so the watch escalated a worker that may have moved."""
    workspace = (tmp_path / "task").resolve()
    workspace.mkdir()
    (workspace / ".git").mkdir()

    def git(run):
        # Only the reflog read fails in the timeout case, so its answer alone decides.
        if "log" in run.argv:
            if case == "timeout":
                raise ValueError("ACTION_TIMEOUT")
            return STAMP if case == "inventory" else _failed()
        if case in ("no commits", "timeout"):
            return b""
        raise ValueError("ACTION_FAILED")

    monkeypatch.setattr(activity, "invoke", git)
    target = workspace / "gone" if case == "missing" else workspace
    # A repository without commits still reads, with an unborn HEAD as its only entry.
    unborn = sha256(os.fsencode(workspace) + b"\0head\0\0").hexdigest()
    assert activity.activity(target, NOW) == (expected and expected | {"removed": unborn})


def _failed() -> bytes:
    raise ValueError("ACTION_FAILED")


def test_only_a_changed_set_of_removed_files_is_work(monkeypatch):
    """Bug: with a tracked file still removed, a notes save changed the folder time that dated
    the removal, so the same removal reopened an escalated stall."""
    clock = [NOW]
    monkeypatch.setattr(status, "now_ms", lambda: clock[0])
    nudged = monitor.Worker(A.host, A.workspace, A.session, NOW, A.since)
    progress = monitor.Progress()
    row = observation(A, work=NOW - monitor.STALL) | {"removed": "a" * 64}
    escalation = (NOW + monitor.ESCALATE, "escalate")
    assert progress.due(nudged, row) == escalation
    clock[0] += monitor.ESCALATE
    assert progress.due(nudged, row | {"notesAt": clock[0]}) == escalation
    clock[0] += monitor.INTERVAL
    assert progress.due(nudged, row | {"removed": "b" * 64}) == (
        clock[0] + monitor.STALL,
        "nudge",
    )


@pytest.mark.parametrize(("sent", "read"), [("a" * 64, "a" * 64), ("../" * 30, None), (7, None)])
def test_a_remote_set_of_removed_files_passes_only_as_a_hash(monkeypatch, sent, read):
    """Bug: the watcher lost the removed set between the read and the stall check, or took any
    value a paired host's answer held."""
    monkeypatch.setattr(status, "now_ms", lambda: NOW)
    agent = {"state": "working", "agentWait": None, "hasLivePty": True, "orcaSessionId": A.session}
    worktrees = [{"path": A.workspace, "agents": [agent]}]
    payload = {"ok": True, "result": {"truncated": False, "worktrees": worktrees}}
    monkeypatch.setattr(status, "read_json", lambda _command: payload)
    found = {A.workspace: {"notesAt": None, "workAt": None, "removed": sent}}
    monkeypatch.setattr(status, "activity", lambda _host, _paths: found)
    (row,) = status.observe("orca", A.host, [A.workspace])[0]
    assert row["removed"] == read


WHOLE = {"notesAt": None, "workAt": NOW, "removed": "0" * 64}


@pytest.mark.parametrize(
    ("record", "read"),
    [
        (WHOLE, True),
        ({}, False),
        ({"notesAt": None, "removed": "0" * 64}, False),
        (WHOLE | {"workAt": "1"}, False),
        (WHOLE | {"removed": "zz"}, False),
        (None, False),
    ],
    ids=["whole", "empty", "missing-time", "text-time", "bad-digest", "none"],
)
def test_a_paired_host_record_counts_as_read_only_when_whole(record, read):
    """Bug: a paired host that answered an empty record for a nudged worker counted as a read with
    no work, so the watch escalated a worker it knew nothing about."""
    assert status.complete(record) is read


@pytest.mark.parametrize(
    "record", [{}, {"notesAt": None, "workAt": None}], ids=["empty", "partial"]
)
def test_a_partial_paired_host_record_leaves_the_nudged_worker_unread(monkeypatch, record):
    """The watch waits on a record it cannot trust instead of escalating the worker."""
    monkeypatch.setattr(status, "now_ms", lambda: CLOCK)
    agent = {"state": "working", "agentWait": None, "hasLivePty": True, "orcaSessionId": A.session}
    worktrees = [{"path": A.workspace, "agents": [agent]}]
    payload = {"ok": True, "result": {"truncated": False, "worktrees": worktrees}}
    monkeypatch.setattr(status, "read_json", lambda _command: payload)
    monkeypatch.setattr(status, "activity", lambda _host, _paths: {A.workspace: record})
    nudged = monitor.Worker(A.host, A.workspace, A.session, CLOCK - monitor.ESCALATE, A.since)
    assert [item["review"] for item in monitor.sample("orca", [nudged], {})[0]] == []


@pytest.mark.parametrize(("agents", "live"), [(1, True), (0, False), (2, False)])
def test_an_agy_worker_is_live_only_as_the_one_agy_process_in_its_folder(
    monkeypatch, tmp_path, agents, live
):
    """agy has no live terminal in Orca, so its own process is the only liveness evidence."""
    seen = []
    monkeypatch.setattr(activity.launch_identity, "read", lambda *_a, **_k: {"session_id": "s"})
    monkeypatch.setattr(activity.context_meter, "agy_count", lambda *_a: 4)
    monkeypatch.setattr(
        activity.process_tree, "agents", lambda tool, folder: seen.append((tool, folder)) or agents
    )
    assert activity.agy(tmp_path) == {"session": "s", "compactions": 4, "live": live}
    assert seen == [("agy", str(tmp_path))]


def test_an_unreadable_agy_store_gives_no_record(monkeypatch, tmp_path):
    def unreadable(*_args):
        raise sqlite3.OperationalError("locked")

    monkeypatch.setattr(activity.launch_identity, "read", lambda *_a, **_k: {"session_id": "s"})
    monkeypatch.setattr(activity.context_meter, "agy_count", unreadable)
    assert activity.agy(tmp_path) is None
