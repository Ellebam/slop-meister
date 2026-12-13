"""Prose manager lines, oversized records, mailed handoffs and unnamed agents keep their data."""

from datetime import UTC, datetime
import json
import os

import pytest

from slopmeister.session import launch_identity
from slopmeister.threads.timing import cli, live
from slopmeister.threads.timing import records as native_records
from slopmeister.threads.timing.events import MANAGER, command_kind, manager
from tests.support.timing_live import NOW, event, log, stamp
from tests.support.timing_live import setup_live as setup_live


@pytest.mark.parametrize(
    ("line", "expected"),
    [
        ("- Manager: `sample-mgr`, host Mac, `run:run_abc123`.", ("Mac", "run_abc123")),
        (
            "- Manager and your sole recovery owner: sample-mgr, Mac, run:run_abc123. Send.",
            ("Mac", "run_abc123"),
        ),
        (
            "- Manager and sole recovery owner: mgr, Mac `run:run_abc123`. Other: `run:run_x`.",
            ("Mac", "run_abc123"),
        ),
        (
            "- Manager and relay route for the operator's answers: bot:Lead (Mac). Mail it.",
            ("Mac", "bot:Lead"),
        ),
        (
            "- Manager and Mac recovery owner: `bot:Scout`. Mac dispatcher: `bot:Dispatcher`.",
            (None, "bot:Scout"),
        ),
        ("- Manager is bot:Lead (Mac).", ("Mac", "bot:Lead")),
        ("- Manager: run:run_ABC-123, host Mac.", ("Mac", "run_ABC-123")),
        ("- Manager: bot:Lead, the recovery owner.", (None, "bot:Lead")),
        (
            "- Manager: bot:8a94d1db-2183-4bd3-abdf-4ff3af615b50 (Mac).",
            ("Mac", "bot:8a94d1db-2183-4bd3-abdf-4ff3af615b50"),
        ),
    ],
)
def test_prose_manager_lines_name_their_manager(line, expected):
    assert [manager(sentence) for sentence in MANAGER.findall(line)] == [expected]


@pytest.mark.parametrize(
    "line",
    [
        "- Managers first. Ask run:run_abc123.",
        "- Manager mail 2026-11-25: run:run_abc123",
        "- Manager: bot:Build | Manager.",
        "- Manager: `bot:Build | Manager`.",
    ],
)
def test_other_manager_text_names_no_manager(line):
    assert not list(filter(None, map(manager, MANAGER.findall(line))))


def test_bot_manager_reaches_the_live_row(setup_live):
    _, _, path = setup_live
    prose = "- Manager and relay route: bot:Lead (Mac). Mail it."
    path.write_text(path.read_text().replace("`sample-wave`, host Mac, `run:run_abc123`", "x"))
    path.write_text(path.read_text().replace("- Manager and your sole recovery owner: x.", prose))
    (measured,) = live.rows("Linux")
    assert (measured["manager_host"], measured["manager"]) == ("Mac", "bot:Lead")


def test_redispatch_to_the_other_tool_keeps_the_manager(setup_live, monkeypatch):
    home, workspace, old = setup_live
    os.utime(old, (NOW - 10, NOW - 10))
    session_id, path = log(home, workspace, tool="claude", manager="")
    text = path.read_text().replace(stamp(0), stamp(950))
    path.write_text(text.replace("Mode: spine", "Mode: spine\\n## Resume"))
    launch_identity.write(workspace, (workspace.name, "claude", session_id))
    entry = {"handle": "term_two", "agentIdentity": "claude", "worktreePath": str(workspace)}
    monkeypatch.setattr(live, "inventory", lambda: [entry])
    (measured,) = live.rows("Linux")
    assert measured["tool"] == "claude"
    assert (measured["manager_host"], measured["manager"]) == ("Mac", "run_abc123")


def test_unnamed_agent_in_a_launched_workspace_stays_in_the_reading(setup_live, monkeypatch):
    _, workspace, _ = setup_live
    entry = {
        "handle": "term_one",
        "agentIdentity": None,
        "worktreePath": str(workspace),
        "executionHostId": "local",
    }
    assert live._running(entry)
    monkeypatch.setattr(live, "inventory", lambda: [entry])
    (measured,) = live.rows("Linux")
    assert measured["tool"] == "codex"
    assert measured["stage"] == "implement"
    launch_identity.path(workspace).unlink()
    assert not live._running(entry)


@pytest.mark.parametrize("damage", ["unconfirmed", "omitted"])
def test_unnamed_agent_with_unknown_tool_is_unknown(setup_live, monkeypatch, damage):
    _, workspace, _ = setup_live
    identity = launch_identity.path(workspace)
    value = json.loads(identity.read_text())
    identity.write_text(json.dumps({**value, "workspace": "/elsewhere"}))
    entry = {
        "handle": "term_one",
        "worktreePath": str(workspace),
        "executionHostId": "local",
    }
    if damage == "unconfirmed":
        entry["agentIdentity"] = None
    monkeypatch.setattr(live, "inventory", lambda: [entry])
    (measured,) = live.rows("Linux")
    assert (measured["tool"], measured["state"], measured["stage"]) == (None, "unknown", None)


def test_history_stopped_by_its_bound_still_estimates_from_the_newest(setup_live, monkeypatch):
    home, _, _ = setup_live
    _, older = log(home, home / "sample-2-history", closed=True)
    os.utime(older, (NOW - 100, NOW - 100))
    _, newer = log(home, home / "sample-3-history", closed=True)
    newer.write_text(newer.read_text().replace(stamp(600), stamp(800)))
    os.utime(newer, (NOW, NOW))
    monkeypatch.setattr(live.history, "MAX_FILES", 2)
    (measured,) = live.rows("Linux")
    assert measured["state"] == "known"
    assert measured["estimate_sessions"] == 1
    assert measured["expected_finish_at"] == measured["step_started_at"] + 600


SEND = "/usr/bin/orca-ide orchestration send --to bot:A --type status"


@pytest.mark.parametrize(
    ("command", "kind"),
    [
        (SEND + " --subject '123 ready: PR 1' --body x", "handoff"),
        (SEND + " --subject Done --body x", "handoff"),
        (SEND + ' --subject "Worker\'s handoff" --body x', "handoff"),
        (SEND + " --subject 'Not ready: checks failed' --body x", "other"),
        (SEND + " --subject 'Context redispatch' --body \"--subject 'Ready'\"", "other"),
        ("echo \"orca orchestration send --subject 'ready'\"", "other"),
    ],
)
def test_only_the_subject_of_a_real_send_marks_a_handoff(command, kind):
    assert command_kind(command) == kind


def test_mailed_testing_handoff_enters_accept(setup_live):
    home, workspace, _ = setup_live
    session_id, path = log(home, workspace, closed=True)
    mail = (
        "orca orchestration send --to bot:Lead --type status --subject '123 ready: PR 1' --body x"
    )
    rows = [json.loads(line) for line in path.read_text().splitlines()]
    rows = [row for row in rows if "AgentMessage" not in json.dumps(row)]
    rows.insert(-1, event(500, "CommandExecution", command=["sh", "-c", mail], exit_code=0))
    path.write_text("".join(json.dumps(row) + "\n" for row in rows))
    launch_identity.write(workspace, (workspace.name, "codex", session_id))
    (measured,) = live.rows("Linux")
    assert measured["stage"] == "accept"
    assert measured["step_started_at"] == round(datetime.fromisoformat(stamp(500)).timestamp())
    path.write_text(path.read_text().replace('"exit_code": 0}', '"exit_code": 1}', 1))
    (measured,) = live.rows("Linux")
    assert measured["stage"] != "accept"


def test_since_leaves_out_an_oversized_record_and_says_so(setup_live, monkeypatch, capsys):
    home, _, path = setup_live
    log(home, home / "sample-2-history", closed=True)
    monkeypatch.setattr(native_records, "MAX_LINE_BYTES", 1024)
    record = {"type": "event_msg", "timestamp": stamp(950), "payload": {"x": "y" * 2048}}
    path.write_text(path.read_text() + json.dumps(record) + "\n")
    os.utime(path, (NOW, NOW))
    monkeypatch.setattr(cli, "_tester_runs_home", lambda: home / "runs")
    since = datetime.fromtimestamp(NOW - 86400, UTC).isoformat()
    assert cli.main(["--since", since]) == 0
    out, err = capsys.readouterr()
    assert len(out.splitlines()) == 1
    assert "left out 1 session records over the native read limit" in err
    monkeypatch.setattr(native_records, "MAX_LINE_BYTES", 8 * 1024 * 1024)
    path.write_text(path.read_text() + "[1]\n")
    cli.main(["--since", since])
    assert "left out" not in capsys.readouterr().err


def test_live_row_carries_the_usual_length_of_its_step(setup_live):
    home, _, _ = setup_live
    (measured,) = live.rows("Linux")
    assert (measured["step_usual_seconds"], measured["step_usual_sessions"]) == (None, 0)
    log(home, home / "sample-2-history", closed=True)
    _, path = log(home, home / "sample-3-history", closed=True)
    path.write_text(path.read_text().replace(stamp(400), stamp(500)))
    os.utime(path, (NOW, NOW))
    log(home, home / "other-1-history", closed=True)
    (measured,) = live.rows("Linux")
    assert measured["stage"] == "implement"
    assert (measured["step_usual_seconds"], measured["step_usual_sessions"]) == (250, 2)
