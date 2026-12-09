"""Owners see each worker's compaction count, and are offered a worker past the limit."""

import json

from slopmeister.session import launch_identity
from slopmeister.session import worker_status_progress as monitor
from slopmeister.session import worker_status_read as status
from slopmeister.session import worker_status_watch as watch
from tests.unit.session.test_worker_status import CHAT, NOW, A, observation


def meter(workspace, count):
    figures = {"current": 1, "peak": 2, "window": 10}
    row = {"client": "claude", "model": "m", "context": figures, "compactions": {"count": count}}
    reading = {"schema": 1, "available": True, "complete": True, "live": True, "malformed": 0}
    return reading | {"sessions": [row | {"workspace": workspace.rsplit("/", 1)[1]}]}


def test_status_shows_the_meter_count_only_for_one_matching_row(monkeypatch):
    """Bug: owners saw no compaction count in status, so no owner could act on a worker past
    the limit that never sent its own request. agy writes no log the meter reads and Orca names
    it antigravity with no live terminal, so an agy worker had neither count nor liveness."""
    live = {"agentType": "claude", "hasLivePty": True}
    agents = {
        # The meter counts only live agents, so an older row beside the live one has no count.
        "/opt/a": [live, {"agentType": "claude"}],
        "/opt/b": [{"agentType": "codex", "hasLivePty": True}],
        "/opt/c": [live],
        "/opt/d": [{"agentType": "antigravity"}],
    }
    worktrees = [{"path": path, "agents": listed} for path, listed in agents.items()]
    payload = {"ok": True, "result": {"truncated": False, "worktrees": worktrees}}
    monkeypatch.setattr(status, "read_json", lambda _command: payload)
    record = {"session": "s", "compactions": 5, "live": True}
    stamp = {"notesAt": None, "workAt": None, "removed": "0" * 64, "agy": record}
    monkeypatch.setattr(status, "activity", lambda _host, _paths: {"/opt/d": stamp})
    monkeypatch.setattr(status, "account_status", lambda *_: {})
    figures = {"current": 1, "peak": 2, "window": 10}
    meter = {"schema": 1, "available": True, "complete": True, "live": True, "malformed": 0}
    meter["sessions"] = [
        {"client": client, "workspace": name, "model": "m", "context": figures, "compactions": n}
        for client, name, n in (
            ("claude", "a", {"count": 4}),
            ("claude", "b", {"count": 9}),
            *[("claude", "c", {"count": 1})] * 2,
        )
    ]
    hosts = []
    monkeypatch.setattr(status.context_meter, "read", lambda host: hosts.append(host) or meter)
    result = status.status("orca", "local", None)["workers"]
    # A tool mismatch and two rows for one workspace are unknown, never a guessed count.
    assert [(row["tool"], row["live"], row["compactions"]) for row in result] == [
        ("claude", True, 4),
        ("claude", False, None),
        ("codex", True, None),
        ("claude", True, None),
        ("agy", True, 5),
    ]
    assert all("agy" not in row for row in result)
    status.status("orca", "agent-host", None)
    assert hosts == ["local", "agent-host"]


OFFER = {"host": "local", "workspace": A.workspace, "orcaSessionId": A.session}
OFFER = OFFER | {"review": "redispatch"}


def redispatch_watch(tmp_path, monkeypatch, row, compactions):
    """One sample and send of a watch over A, returning only its redispatch offers."""
    owner = watch.Owner(str(tmp_path), CHAT, "bot:Lead")
    config = watch.roster({}, owner, [A])
    launch_identity.replace_bytes(tmp_path / "roster.json", json.dumps(config).encode(), mode=0o600)
    monkeypatch.setattr(watch.Owner, "current", lambda *_: True)
    monkeypatch.setattr(status, "now_ms", lambda: NOW)
    monkeypatch.setattr(status, "observe", lambda *_: ([dict(row)], None))
    monkeypatch.setattr(monitor.context_meter, "read", lambda h: meter(A.workspace, compactions[0]))
    progress = {}

    def wake():
        due, _ = monitor.sample("orca", [A], progress)
        watch.send_current("orca", tmp_path, config, due, progress)
        return [item for item in due if item["review"] == "redispatch"]

    return wake


def test_owner_is_offered_each_ended_turn_past_the_compaction_limit_once(tmp_path, monkeypatch):
    """Bug: only the worker could start its own redispatch, so a worker past the limit that
    never sent a request ran on, and its recovery owner was never told."""
    row = observation(A, response="same reply", completed=NOW) | {"state": "done"}
    wake = redispatch_watch(tmp_path, monkeypatch, row, [3])

    def refused(*_):
        raise status.ReadError("send failed")

    monkeypatch.setattr(watch, "notify", refused)
    assert wake() == [OFFER]
    sent = []
    monkeypatch.setattr(watch, "notify", lambda *args: sent.append(args[2]))
    assert wake() == [OFFER] and sent == [[OFFER]]
    assert wake() == []
    # A later turn may end with the same reply, and it is a new turn to offer.
    row["responseAt"] = NOW + 1
    assert wake() == [OFFER]


def test_owner_is_not_offered_a_worker_below_the_limit_or_without_an_ended_turn(
    tmp_path, monkeypatch
):
    row = observation(A, response="reply", completed=NOW) | {"state": "done"}
    compactions = [2]
    wake = redispatch_watch(tmp_path, monkeypatch, row, compactions)
    monkeypatch.setattr(watch, "notify", lambda *_: None)
    assert wake() == []
    compactions[0] = 3
    for change in ({"state": "working"}, {"wait": "interactive"}, {"responseAt": None}):
        row.update(change)
        assert wake() == []
        row.update(state="done", wait=None, responseAt=NOW)
    assert wake() == [OFFER]


def test_a_restarted_watch_keeps_its_offer_and_reads_an_older_record(tmp_path, monkeypatch):
    """Bug: a restarted watch read its saved turn as a list, which never equals Orca's turn, so
    it offered the same ended turn again, and a record saved before the upgrade stopped it."""
    row = observation(A, response="reply", completed=NOW) | {"state": "done"}
    wake = redispatch_watch(tmp_path, monkeypatch, row, [3])
    monkeypatch.setattr(watch, "notify", lambda *_: None)
    assert wake() == [OFFER]

    def offers(progress):
        due, _ = monitor.sample("orca", [A], progress)
        return [item for item in due if item["review"] == "redispatch"]

    assert offers(watch.carried(tmp_path)) == []
    saved = watch.stalls(tmp_path)
    watch.keep_stalls(tmp_path, {key: value[: -len(watch.TURNS)] for key, value in saved.items()})
    older = watch.carried(tmp_path)
    assert (older[A.key].turn, older[A.key].offered) == (None, None)
    assert offers(older) == [OFFER]
