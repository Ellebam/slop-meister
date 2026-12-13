"""Check timer deadlines, exact identity and the scope of a wake."""

from dataclasses import asdict
import json
import shutil
import subprocess

import pytest

from slopmeister.session import launch_identity, worker_status
from slopmeister.session import worker_status_progress as monitor
from slopmeister.session import worker_status_read as status
from slopmeister.session import worker_status_watch as watch

NOW = 100 * monitor.MINUTE
A = monitor.Worker("local", "/opt/task-a", "a", 0, NOW - monitor.STALL)
B = monitor.Worker("linux", "/opt/task-b", "b", 0, NOW - monitor.STALL)
CHAT = "chat-a"


@pytest.fixture(autouse=True)
def no_meter(monkeypatch):
    """No test reads this machine's Context Meter or reaches a paired host."""
    monkeypatch.setattr(monitor.context_meter, "read", lambda *_a, **_k: None)


def observation(worker, *, work=None, notes=None, response=None, completed=None):
    return {
        "workspace": worker.workspace,
        "tool": "claude",
        "live": True,
        "orcaSessionId": worker.session,
        "workAt": work,
        "notesAt": notes,
        "response": response,
        "responseAt": completed,
        "state": "working",
        "wait": None,
        "activityRead": True,
        "owner": "bot:Lead",
        "hostMeter": {"claude": 0},
    }


def test_sample_checks_again_at_earliest_deadline_and_batches_both_hosts(monkeypatch):
    clock = NOW - monitor.MINUTE
    monkeypatch.setattr(status, "now_ms", lambda: clock)
    monkeypatch.setattr(
        status,
        "observe",
        lambda _binary, host, _paths: ([observation(A if host == "local" else B)], None),
    )
    remembered = {}
    assert monitor.sample("orca", [A, B], remembered) == ([], NOW)
    clock = NOW
    due, _ = monitor.sample("orca", [A, B], remembered)
    assert [(item["host"], item["review"]) for item in due] == [
        ("local", "nudge"),
        ("linux", "nudge"),
    ]


def test_new_work_after_nudge_resets_but_reply_and_notes_do_not():
    nudged = monitor.Worker(A.host, A.workspace, A.session, NOW, A.since)
    progress = monitor.Progress()
    reply = observation(nudged, notes=NOW + 10, response="reply", completed=NOW + 10)
    assert progress.due(nudged, reply) == (NOW + monitor.ESCALATE, "escalate")
    changed = reply | {"workAt": NOW + 5}
    assert progress.due(nudged, changed) == (NOW + 5 + monitor.STALL, "nudge")


def test_repeated_orca_response_does_not_reset_an_episode():
    progress = monitor.Progress()
    row = observation(A, response="same", completed=NOW)
    assert progress.due(A, row) == (NOW + monitor.STALL, "nudge")
    assert progress.due(A, row | {"responseAt": NOW + 1}) == (NOW + monitor.STALL, "nudge")


def test_unknown_host_and_replacement_cannot_be_nudged(monkeypatch):
    def read(_binary, host, _paths):
        if host == "linux":
            raise status.ReadError("unavailable")
        return [observation(A) | {"orcaSessionId": "replacement"}], None

    monkeypatch.setattr(status, "observe", read)
    monkeypatch.setattr(status, "now_ms", lambda: NOW)
    assert monitor.sample("orca", [A, B], {}) == ([], NOW + monitor.INTERVAL)


def test_roster_retains_time_only_for_same_owner_and_worker():
    owner = watch.Owner("/opt/bot", CHAT, "bot:Lead")
    previous = {"owner": asdict(owner), "workers": [asdict(A)]}
    current = monitor.Worker(A.host, A.workspace, A.session, 0, NOW)
    assert watch.roster(previous, owner, [current])["workers"][0]["since"] == A.since
    other = watch.Owner(owner.workspace, "chat-b", owner.run)
    assert watch.roster(previous, other, [current])["workers"][0]["since"] == NOW


@pytest.mark.parametrize("failed_read", [1, 2], ids=["before-sample", "before-notice"])
def test_timer_rechecks_owner_after_an_unavailable_orca_read(tmp_path, monkeypatch, failed_read):
    owner = watch.Owner(str(tmp_path), CHAT, "bot:Lead")
    roster = tmp_path / "roster.json"
    launch_identity.replace_bytes(
        roster, json.dumps(watch.roster({}, owner, [A])).encode(), mode=0o600
    )
    now, reads = NOW, 0
    sent = []

    def current(_owner, _binary):
        nonlocal reads
        reads += 1
        return None if reads == failed_read else True

    def advance(seconds):
        nonlocal now
        now += int(seconds * 1000)

    monkeypatch.setattr(watch.Owner, "current", current)
    monkeypatch.setattr(status, "now_ms", lambda: now)
    monkeypatch.setattr(watch.time, "sleep", advance)
    monkeypatch.setattr(status, "observe", lambda *_: ([observation(A, work=A.since)], None))

    def notify(_binary, _owner, due, _directory):
        sent.append((now, due))
        roster.write_text("{}")

    monkeypatch.setattr(watch, "notify", notify)
    with watch.locked(tmp_path / "timer") as lease:
        watch.timer("orca", owner, tmp_path, lease)

    assert sent == [
        (
            NOW + watch.INTERVAL,
            [
                {
                    "host": A.host,
                    "workspace": A.workspace,
                    "orcaSessionId": A.session,
                    "review": "nudge",
                }
            ],
        )
    ]


def test_configuration_projection_drops_ambiguous_or_invalid_rows(monkeypatch):
    rows = [
        status.agent_row(path, "", {}, NOW)
        | {"workAt": None, "notesAt": None, "activityRead": True}
        for path in ("/opt/a", "/opt/b", "/opt/b")
    ]
    evidence = [
        {"workspace": path, "launchConfiguration": "needs-redispatch"}
        for path in ("/opt/a", "/opt/b", "/opt/c", "/opt/c", "/opt/d", "/opt/../escape")
    ]
    monkeypatch.setattr(status, "observe", lambda *_: (rows, None))
    monkeypatch.setattr(status, "account_status", lambda *_: status.configuration_rows(evidence))
    result = status.status("orca", "local", None)
    assert [row["launchConfiguration"] for row in result["workers"]] == [
        "needs-redispatch",
        "unknown",
        "unknown",
    ]
    assert result["launchConfigurationMissing"] == ["/opt/d"]


@pytest.mark.parametrize("source", ["prompt-text", "title", "hook"])
def test_status_exposes_native_wait_without_prompt_content(source):
    agent = {"agentWait": {"source": source, "reason": "private prompt", "since": NOW}}
    row = status.agent_row(A.workspace, "", agent, NOW)
    assert (row["wait"], row["waitAt"]) == ("interactive", NOW)
    assert "private prompt" not in json.dumps(row)
    assert status.agent_row(A.workspace, "", {}, NOW)["wait"] == "unknown"
    assert status.agent_row(A.workspace, "", {"agentWait": None}, NOW)["wait"] is None


@pytest.mark.parametrize(
    ("value", "interrupted"), [(False, False), (True, True), (None, True), ("no", True)]
)
def test_only_an_explicit_false_reports_a_worker_as_not_interrupted(value, interrupted):
    """Bug: a bot nudged a worker whose turn the operator had interrupted, or whose state Orca
    did not report, though only an explicit false shows its input is free for the nudge."""
    assert (
        status.agent_row(A.workspace, "", {"interrupted": value}, NOW)["interrupted"] is interrupted
    )
    assert status.agent_row(A.workspace, "", {}, NOW)["interrupted"] is True


def test_delivery_rechecks_roster_and_retries_an_unconfirmed_notice(tmp_path, monkeypatch):
    owner = watch.Owner(str(tmp_path), CHAT, "bot:Lead")
    config = watch.roster({}, owner, [A])
    roster = tmp_path / "roster.json"
    launch_identity.replace_bytes(roster, json.dumps(config).encode(), mode=0o600)
    monkeypatch.setattr(watch.Owner, "current", lambda *_: True)
    monkeypatch.setattr(status, "observe", lambda *_: ([observation(A)], None))
    monkeypatch.setattr(status, "now_ms", lambda: NOW)
    progress = {}
    due, _ = monitor.sample("orca", [A], progress)

    def refused(*_):
        raise status.ReadError("send failed")

    monkeypatch.setattr(watch, "notify", refused)
    watch.send_current("orca", tmp_path, config, due, progress)
    assert monitor.sample("orca", [A], progress)[0] == due

    sent = []
    monkeypatch.setattr(watch, "notify", lambda *args: sent.append(args))
    roster.write_text("{}")
    watch.send_current("orca", tmp_path, config, due, progress)
    assert due and not sent


def test_stopped_or_waiting_turn_never_wakes_a_bot(monkeypatch):
    """Bug: a bot was woken for an ended turn or a native wait, which the worker reports by its
    own mail, so the bot spent a turn on a worker that needed nothing from it."""
    monkeypatch.setattr(status, "now_ms", lambda: NOW + monitor.STALL)
    row = observation(A, response="question", completed=NOW) | {"state": "done"}
    progress = monitor.Progress()
    assert progress.due(A, row) is None
    assert progress.due(A, row | {"wait": "interactive"}) is None
    assert progress.due(A, observation(A) | {"wait": "interactive"}) is None


@pytest.mark.parametrize(
    "fields",
    [
        {"state": "done"},
        {"state": "idle"},
        {"state": "waiting"},
        {"state": "blocked"},
        {"state": "unverifiable"},
        {"wait": "unknown"},
        {"wait": "ci"},
    ],
    ids=["done", "idle", "waiting", "blocked", "unverifiable", "unknown-wait", "known-wait"],
)
def test_worker_that_is_not_expected_to_work_never_stalls(monkeypatch, fields):
    now = NOW
    monkeypatch.setattr(status, "now_ms", lambda: now)
    row = observation(A, work=NOW - 10 * monitor.STALL) | fields
    monkeypatch.setattr(status, "observe", lambda *_: ([row], None))
    progress = {}
    for _ in range(3):
        now += monitor.STALL
        assert monitor.sample("orca", [A], progress)[0] == []


def test_bot_is_not_woken_for_waits_ended_turns_or_identities(monkeypatch):
    monkeypatch.setattr(status, "now_ms", lambda: NOW)
    rows = {
        A.workspace: observation(A, work=NOW) | {"wait": "interactive"},
        B.workspace: observation(B, response="question", completed=NOW) | {"state": "done"},
    }
    monkeypatch.setattr(
        status,
        "observe",
        lambda _b, host, _p: ([rows[A.workspace if host == "local" else B.workspace]], None),
    )
    missing = monitor.Worker("local", "/opt/task-c", "c", 0, A.since)
    assert monitor.sample("orca", [A, B, missing], {})[0] == []


@pytest.mark.parametrize("listed", [True, False], ids=["empty-agents", "unlisted"])
def test_worker_without_an_orca_agent_shows_and_stalls_on_local_activity(monkeypatch, listed):
    """Bug: a live launcher worker whose Orca terminal lost its pane had no agent row, so status
    dropped it and the watch, keyed on its Orca ID, could not cover it."""
    clock = NOW - monitor.MINUTE
    path = "/opt/task-o"
    result: dict[str, object] = {
        "truncated": False,
        "worktrees": [{"path": path, "agents": []}] if listed else [],
    }
    payload = {"ok": True, "result": result}
    monkeypatch.setattr(status, "now_ms", lambda: clock)
    monkeypatch.setattr(status, "read_json", lambda _command: payload)
    found = {"notesAt": None, "workAt": NOW - monitor.STALL, "removed": "0" * 64}
    # The activity read finds no folder for a removed workspace, so it gets no row.
    monkeypatch.setattr(
        status,
        "activity",
        lambda _host, paths, **_kw: {str(p): found if p.name != "gone" else None for p in paths},
    )
    monkeypatch.setattr(
        status, "account_status", lambda *_: {path: "healthy", "/opt/gone": "healthy"}
    )
    rows = status.status("orca", "local", None)["workers"]
    assert [(row["workspace"], row["state"], row["progressMinutes"]) for row in rows] == [
        (path, status.ORPHAN, 14)
    ]
    # Orca's answer says nothing about the agents of a host it omitted, so status adds no row.
    for scope in (
        {"omittedHostIds": ["local"]},
        {"omittedHostSelectors": [{"selector": "--environment local"}]},
    ):
        result["hostScope"] = scope
        assert status.status("orca", "local", None)["workers"] == []
    del result["hostScope"]

    orphan = watch.member(["local", path, "none", "0"], NOW - monitor.STALL)
    identified = monitor.Worker("local", path, A.session, 0, NOW - monitor.STALL)
    assert monitor.read_workers("orca", [identified]) == {identified.key: None}
    progress = {}
    assert monitor.sample("orca", [orphan], progress) == ([], NOW)
    clock = NOW
    assert monitor.sample("orca", [orphan], progress)[0] == [
        {"host": "local", "workspace": path, "orcaSessionId": "", "review": "nudge"}
    ]

    # Once Orca lists an agent again, only its exact ID can be watched, whatever state it reports.
    agent = {"state": status.ORPHAN, "agentWait": None, "hasLivePty": True}
    payload["result"]["worktrees"] = [{"path": path, "agents": [agent]}]
    assert monitor.read_workers("orca", [orphan]) == {orphan.key: None}


def test_a_lookup_that_hangs_after_closing_its_output_is_a_read_error(monkeypatch):
    """Bug: the final wait's timeout escaped the status reader, so the stall timer stopped."""

    def hang(run):
        raise subprocess.TimeoutExpired(run.argv, run.timeout)

    monkeypatch.setattr(status, "invoke", hang)
    with pytest.raises(status.ReadError):
        status.read_json(["orca", "terminal", "list"])


@pytest.mark.parametrize("truncated", [False, True], ids=["whole-list", "cut-off-list"])
def test_a_host_with_more_than_a_hundred_workspaces_is_read_whole_or_not_at_all(
    monkeypatch, truncated
):
    """Bug: a host with 105 workspaces made every status read fail, because the read asked Orca
    for only 100 rows and refused the cut-off list. A list Orca still cuts off stays refused."""
    worktrees = [{"path": f"/opt/task-{n}", "agents": [{"state": "working"}]} for n in range(105)]
    payload = {"ok": True, "result": {"truncated": truncated, "worktrees": worktrees}}
    commands, sent = [], []
    monkeypatch.setattr(status, "read_json", lambda command: commands.append(command) or payload)
    found = {"notesAt": None, "workAt": None, "removed": "0" * 64}
    monkeypatch.setattr(
        status,
        "activity",
        lambda _host, paths, **_kw: sent.append(paths) or dict.fromkeys(map(str, paths), found),
    )
    if truncated:
        with pytest.raises(status.ReadError, match="incomplete Orca status"):
            status.observe("orca", "agent-host")
        return
    rows, _ = status.observe("orca", "agent-host")
    assert len(rows) == 105
    assert commands[0][commands[0].index("--limit") + 1] == "10000"
    # The remote activity read refuses more than STATUS_LIMIT paths, so the rest stay unread.
    assert [len(paths) for paths in sent] == [status.STATUS_LIMIT]
    assert sum(row["activityRead"] for row in rows) == status.STATUS_LIMIT


def test_activity_for_a_path_that_status_did_not_ask_for_adds_no_worker(monkeypatch):
    """A paired host may answer with anything. With room for one of two expected workspaces, a
    record for the other must not become a worker row."""
    worktrees = [{"path": f"/opt/task-{n}", "agents": [{"state": "working"}]} for n in range(99)]
    payload = {"ok": True, "result": {"truncated": False, "worktrees": worktrees}}
    monkeypatch.setattr(status, "read_json", lambda _command: payload)
    found = {"notesAt": None, "workAt": None, "removed": "0" * 64}
    everything = dict.fromkeys(["/opt/gone-1", "/opt/gone-2"], found)
    monkeypatch.setattr(status, "activity", lambda *_a, **_kw: everything)
    rows, _ = status.observe("orca", "agent-host", None, ["/opt/gone-2", "/opt/gone-1"])
    assert [row["workspace"] for row in rows if row["state"] == status.ORPHAN] == ["/opt/gone-1"]


def test_status_explains_missing_node_on_stderr_only_for_local_reads(monkeypatch, capsys, tmp_path):
    """Bug: plain ssh omits Homebrew from PATH, leaving local compactions silently unknown."""
    monkeypatch.setattr(worker_status.prompt_record, "orca", lambda: "orca")
    monkeypatch.setattr(status, "status", lambda _b, host, _c: {"host": host, "workers": []})
    monkeypatch.setattr(status, "local_activity", lambda *_a, **_k: {})
    monkeypatch.setattr(shutil, "which", lambda _name: None)
    assert worker_status.main(["status"]) == 0
    captured = capsys.readouterr()
    assert json.loads(captured.out) == {"host": "local", "workers": []}
    lines = captured.err.splitlines()
    assert len(lines) == 1 and "node" in lines[0] and "--environment <host>" in lines[0]
    for argv in (["status", "--environment", "agent-host"], ["activity", str(tmp_path)]):
        assert worker_status.main(argv) == 0
        assert capsys.readouterr().err == ""
    monkeypatch.setattr(shutil, "which", lambda name: "/usr/bin/node" if name == "node" else None)
    assert worker_status.main(["status"]) == 0
    assert capsys.readouterr().err == ""
