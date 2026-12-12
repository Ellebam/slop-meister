"""Antigravity spine workers get stages and estimates, and each workspace and tool one row."""

import hashlib
import json
import sqlite3

from slopmeister.session import context_meter, launch_identity
from slopmeister.threads.timing import agy, cli, live
from tests.support.timing_live import agy_command, agy_kickoff, agy_log, review, stamp
from tests.support.timing_live import setup_live as setup_live

REPORTED = "**Result** ready\n**Your move** test"


def planned(home, workspace, *, closed=False, bound=None):
    """A plan review that ran in the background, then a source edit, then maybe the report."""
    started = [
        (100, "PLANNER_RESPONSE", {"tool_calls": [_run(review("plan"))]}),
        (101, "GENERIC", {"status": "RUNNING", "content": "task id: conversation/task-1"}),
    ]
    ended = _task_end(120, "task-1", "finished with result:\nCommand exited with code 0")
    edit = {
        "name": "edit_file",
        "args": {"Path": "/work/code.py", "Target": "a", "Replacement": "b"},
    }
    rows = [agy_kickoff(), *started, ended, (200, "PLANNER_RESPONSE", {"tool_calls": [edit]})]
    rows += [(210, "GENERIC", {"content": "edited"})]
    if closed:
        rows += agy_command(400, review("diff"))
        rows += [(600, "PLANNER_RESPONSE", {"content": REPORTED})]
    return agy_log(home, bound or [workspace], rows)


def _task_end(offset, task, outcome):
    return (offset, "SYSTEM_MESSAGE", {"content": f'Task id "conversation/{task}" {outcome}'})


def _run(command):
    return {"name": "run_command", "args": {"CommandLine": command}}


def _terminal(workspace, agent="antigravity", handle="term_agy"):
    return {"handle": handle, "agentIdentity": agent, "worktreePath": str(workspace)}


def agy_shell(path):
    return [_terminal(path, None, "term_a"), _terminal(path), _terminal(path, None)]


def _launched(home, monkeypatch, *, bound=None, entries=None):
    workspace = home / "sample-5-agy"
    workspace.mkdir()
    conversation, _ = planned(home, workspace, bound=bound)
    launch_identity.write(workspace, (workspace.name, "agy", conversation))
    found = entries(workspace) if entries else [_terminal(workspace)]
    monkeypatch.setattr(live, "inventory", lambda: found)
    return workspace


def test_running_agy_worker_gets_its_stage(setup_live, monkeypatch):
    home, _, _ = setup_live
    _launched(home, monkeypatch)
    (measured,) = live.rows("Linux")
    assert (measured["tool"], measured["state"], measured["stage"]) == ("agy", "known", "implement")
    assert (measured["manager_host"], measured["manager"]) == ("Mac", "run_abc123")
    assert live._running({**_terminal(home), "executionHostId": "local"})


def test_conversation_bound_elsewhere_stays_unknown(setup_live, monkeypatch):
    home, _, _ = setup_live
    _launched(home, monkeypatch, bound=[home / "other-1-task"])
    (measured,) = live.rows("Linux")
    assert (measured["tool"], measured["state"], measured["stage"]) == ("agy", "unknown", None)


def test_shell_tab_beside_a_worker_gives_one_row_per_workspace_and_tool(setup_live, monkeypatch):
    home, workspace, _ = setup_live
    shell = {"handle": "term_shell", "agentIdentity": None, "worktreePath": str(workspace)}
    worker = {"handle": "term_one", "agentIdentity": "codex", "worktreePath": str(workspace)}
    monkeypatch.setattr(live, "inventory", lambda: [shell, worker])
    (alone,) = live.rows("Linux")
    agy_workspace = _launched(home, monkeypatch, entries=agy_shell)
    monkeypatch.setattr(live, "inventory", lambda: [shell, worker, *agy_shell(agy_workspace)])
    measured = live.rows("Linux")
    assert sorted((row["name"], row["tool"], row["stage"]) for row in measured) == [
        ("sample-1-task", "codex", "implement"),
        ("sample-5-agy", "agy", "implement"),
    ]
    expected = hashlib.sha256((str(workspace.resolve()) + "codex").encode()).hexdigest()[:20]
    assert alone["session"] == expected
    assert expected in {row["session"] for row in measured}


def test_terminals_without_a_workspace_keep_their_own_rows(setup_live, monkeypatch):
    found = [{"handle": f"term_{n}", "agentIdentity": "claude"} for n in (1, 2)]
    monkeypatch.setattr(live, "inventory", lambda: found)
    measured = live.rows("Linux")
    assert len({row["session"] for row in measured}) == 2


def test_finished_agy_task_counts_once_in_estimates_and_since(setup_live, monkeypatch, capsys):
    home, _, _ = setup_live
    first, visited = home / "sample-6-agy", home / "sample-7-visited"
    planned(home, first, closed=True, bound=[first, visited])
    (measured,) = live.rows("Linux")
    assert measured["estimate_sessions"] == 1
    assert cli.main(["--since", stamp(0)]) == 0
    found = [json.loads(line) for line in capsys.readouterr().out.splitlines()]
    (finished,) = [row for row in found if row["tool"] == "agy"]
    assert finished["name"] == first.name
    assert {"plan-review", "implement", "accept"} <= set(finished["entered"])


def test_broken_store_or_unconfirmed_identity_leaves_one_unknown_agy_row(setup_live, monkeypatch):
    home, _, _ = setup_live
    workspace = _launched(home, monkeypatch, entries=agy_shell)
    (home / context_meter.AGY_STORE / "conversation_summaries.db").write_text("not a database")
    (broken,) = live.rows("Linux")
    assert (broken["tool"], broken["state"], broken["stage"]) == ("agy", "unknown", None)
    launch_identity.write(workspace, (workspace.name, "agy", None))
    (prepared,) = live.rows("Linux")
    assert (prepared["tool"], prepared["state"]) == ("agy", "unknown")


def test_missing_or_unreadable_agy_store_keeps_other_tools(setup_live, capsys):
    home, _, _ = setup_live
    assert agy.conversations(home) == []
    (home / context_meter.AGY_STORE).mkdir(parents=True)
    (home / context_meter.AGY_STORE / "conversation_summaries.db").write_text("not a database")
    assert agy.conversations(home) == []
    (measured,) = live.rows("Linux")
    assert (measured["tool"], measured["state"]) == ("codex", "known")
    assert cli.main(["--since", stamp(0)]) == 0
    assert [json.loads(line)["tool"] for line in capsys.readouterr().out.splitlines()] == ["codex"]


def test_reader_keeps_retries_in_one_turn_and_background_outcomes(tmp_path):
    merge, handoff = (
        "gh pr merge 7 --squash",
        "orca orchestration send --subject 'Ready for testing'",
    )
    rows = [
        agy_kickoff(),
        (50, "PLANNER_RESPONSE", {"status": "ERROR", "error": "model overloaded"}),
        *agy_command(55, "gh pr merge 7", result="Permission denied.", status="ERROR"),
        (60, "PLANNER_RESPONSE", {"tool_calls": [_run(merge), _run(handoff)]}),
        (61, "GENERIC", {"status": "RUNNING", "content": "task id: conversation/task-1"}),
        (62, "GENERIC", {"status": "RUNNING", "content": "task id: conversation/task-2"}),
        _task_end(80, "task-1", "finished with result:\nCommand exited with code 1"),
        _task_end(90, "task-2", "was canceled with result:"),
        (95, "CHECKPOINT", {"status": "DONE", "content": context_meter.COMPACTION + "\nsummary"}),
        (100, "PLANNER_RESPONSE", {"content": REPORTED}),
    ]
    conversation, path = agy_log(tmp_path, [tmp_path / "sample-1-task"], rows)
    session = agy.read(str(path), "/work")
    assert (session.session_id, session.cwd, session.mode) == (conversation, "/work", "spine")
    assert [(turn.seconds, turn.report) for turn in session.turns] == [(100, True)]
    assert [(c.kind, c.failed) for c in session.commands] == [("other", True)] * 3
    assert [user.kind for user in session.users] == ["kickoff", "notify", "notify"]
    assert session.compactions == 1


def test_background_inbox_check_carries_the_relayed_answer(tmp_path):
    check = "orca orchestration check --run run_one --json"
    envelope = {
        "ok": True,
        "result": {"messages": [{"body": "[board answer 2 relayed by manager group] A"}]},
    }
    rows = [
        agy_kickoff(),
        (10, "PLANNER_RESPONSE", {"content": REPORTED}),
        (
            30,
            "USER_INPUT",
            {
                "content": "You have 1 orchestration message. Run `orca orchestration check"
                " --run run_one`."
            },
        ),
        (31, "PLANNER_RESPONSE", {"tool_calls": [_run(check)]}),
        (32, "GENERIC", {"status": "RUNNING", "content": "task id: conversation/task-1"}),
        _task_end(
            40,
            "task-1",
            "finished with result:\nCommand exited with code 0.\nCommand output:\n"
            + json.dumps(envelope),
        ),
    ]
    _, path = agy_log(tmp_path, [tmp_path / "sample-1-task"], rows)
    session = agy.read(str(path), "/work")
    assert [(user.kind, user.source) for user in session.users][1:] == [
        ("operator", "relayed"),
        ("notify", ""),
    ]


def test_malformed_binding_or_transcript_skips_only_that_conversation(setup_live, capsys):
    home, _, _ = setup_live
    good = home / "sample-6-agy"
    conversation, _ = planned(home, good, closed=True)
    bad = [agy_kickoff(), (10, "PLANNER_RESPONSE", {"tool_calls": 3})]
    agy_log(home, [home / "sample-8-agy"], bad)
    database = home / context_meter.AGY_STORE / "conversation_summaries.db"
    with sqlite3.connect(database) as db:
        uris = json.dumps(["file://[", good.resolve().as_uri()])
        db.execute(
            "update conversation_summaries set workspace_uris = ? where conversation_id = ?",
            (uris, conversation),
        )
    assert [workspace for _, workspace in agy.conversations(home)][0] == str(good.resolve())
    assert [row["tool"] for row in live.rows("Linux")] == ["codex"]
    assert cli.main(["--since", stamp(0)]) == 0
    found = [json.loads(line) for line in capsys.readouterr().out.splitlines()]
    assert sorted((row["tool"], row["name"]) for row in found if row["tool"] == "agy") == [
        ("agy", good.name)
    ]
    assert {"codex"} <= {row["tool"] for row in found}
