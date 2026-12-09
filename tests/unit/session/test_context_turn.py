"""A stall restart and a context redispatch act only on the worker's own live agent."""

import json

import pytest

from slopmeister.session import context_redispatch as context
from slopmeister.session import process_tree
from tests.unit.session.test_context_redispatch import ROUTE, SESSION, WORKSPACE, readings


@pytest.mark.parametrize(
    ("changes", "row", "commands", "action"),
    [
        ({}, {}, None, "restart"),
        ({}, {}, "running-command", "running-command"),
        ({}, {"state": "working"}, None, "turn-not-ended"),
        ({"receiver": "bot:Dispatcher"}, {}, None, "wrong-recovery-owner"),
        ({"windows_clear": False}, {}, None, "window-not-clear"),
        ({}, {"hostId": "runtime:paired"}, None, "unknown-agent"),
        ({}, {"hasLivePty": False}, None, "unknown-agent"),
        ({"orca_session": "another-worker"}, {}, None, "unknown-agent"),
        ({"orca_session": ""}, {}, None, "unknown-agent"),
    ],
)
def test_a_stall_restart_needs_its_owner_worker_an_ended_turn_and_no_running_command(
    monkeypatch, changes, row, commands, action
):
    """Bug: a Hypergrowth bot restarts a stalled worker that is mid-turn, waits on a prompt or
    still runs a background job, restarts another owner's worker, or takes the ended turn of a
    paired host's row, a dead terminal or another worker at the same path."""
    _, status = readings()
    worktree = status["result"]["worktrees"][0]
    worktree["hostId"] = row.get("hostId", "local")
    agent = dict(agentType="claude", state="done", hasLivePty=True, orcaSessionId="worker")
    worktree["agents"][0].update(agent | {k: v for k, v in row.items() if k != "hostId"})
    monkeypatch.setattr(process_tree, "commands", lambda tool, workspace: commands)
    args = dict(workspace=WORKSPACE, tool="claude", session_id="", owner="bot:Lead")
    args.update(receiver="bot:Lead", handoff=True, questions_clear=True, windows_clear=True)
    args.update({"orca_session": "worker"} | changes)
    assert context.stall(status, context.Request(**args)) == action


def test_an_agent_in_an_unknown_directory_leaves_the_worker_unknown(monkeypatch):
    """Bug: lsof skips one Claude process, so a second agent in the workspace goes unseen and
    the restart stops the wrong one or both."""
    monkeypatch.setattr(process_tree, "capture", lambda argv: b"p101\nn/scratch/example-worker\n")
    with pytest.raises(process_tree.ReadError):
        process_tree._directories([101, 102])


def test_a_codex_or_paired_host_stall_stays_with_the_operator(capsys):
    """Bug: Codex helpers look like commands and a paired host's processes are not readable here,
    so a guess would stop running work."""
    assert process_tree.commands("codex", WORKSPACE) == "unsupported-tool"
    argv = ["stall", "--workspace", WORKSPACE, "--tool", "claude", "--host", "linux"]
    assert context.main(argv) == 1
    assert json.loads(capsys.readouterr().out)["action"] == "unknown"


def _turn(state):
    status = readings()[1]
    status["result"]["worktrees"][0]["agents"][0]["state"] = state
    return status


@pytest.fixture
def sleeps(monkeypatch):
    slept = []
    monkeypatch.setattr(context.time, "sleep", slept.append)
    monkeypatch.setattr(context.time, "monotonic", lambda: sum(slept))
    return slept


@pytest.mark.parametrize(
    "states,changes,action,reads",
    [
        (["working", "working", "done"], {}, "redispatch", 2),
        (["working"] * 200, {}, "turn-not-ended", 60),
        (["working", "done"], {"owner": "run:run_manager"}, "wrong-recovery-owner", 0),
        (["working", "done"], {"handoff": False}, "handoff-not-verified", 0),
    ],
)
def test_a_request_from_a_busy_turn_waits_for_that_turn_within_a_bound(
    sleeps, states, changes, action, reads
):
    """Bug: the owner verifies seconds after a worker mails from inside its turn and refuses
    with turn-not-ended, so the worker's only allowed request never leads to a redispatch."""
    later = iter(_turn(s) for s in states[1:])
    args = dict(workspace=WORKSPACE, tool="codex", session_id=SESSION, owner=ROUTE)
    args.update(receiver=ROUTE, handoff=True, questions_clear=True, windows_clear=True)
    request = context.Request(**{**args, **changes})
    assert context.settle(readings()[0], _turn(states[0]), lambda: next(later), request) == action
    assert len(sleeps) == reads and sum(sleeps) <= context.TURN_WAIT


def test_the_verify_command_waits_for_a_busy_turn(sleeps, monkeypatch, capsys):
    monkeypatch.setattr(
        context, "observe", lambda host, _request: (readings()[0], _turn("working"))
    )
    monkeypatch.setattr(context, "_status", lambda host: _turn("done"))
    argv = ["verify", "--workspace", WORKSPACE, "--tool", "codex", "--session-id", SESSION]
    argv += ["--questions-clear", "--windows-clear", "--handoff-checked", "--owner-run", ROUTE]
    assert context.main([*argv, "--self-run", ROUTE, "--host", "linux"]) == 0
    assert json.loads(capsys.readouterr().out) == {"action": "redispatch"} and sleeps == [5]


def test_a_stall_restart_takes_the_named_live_agent_beside_a_dead_one(monkeypatch):
    """Bug: a dead agent row listed first in the workspace made the restart check refuse the
    named live worker, or judge the dead row's turn."""
    _, status = readings()
    worktree = status["result"]["worktrees"][0]
    worktree["hostId"] = "local"
    live = dict(agentType="claude", state="done", agentWait=None, hasLivePty=True, updatedAt=2)
    dead = dict(live, state="working", hasLivePty=None, orcaSessionId="old", updatedAt=1)
    worktree["agents"] = [dead, dict(live, orcaSessionId="worker")]
    monkeypatch.setattr(process_tree, "commands", lambda tool, workspace: None)
    args = dict(workspace=WORKSPACE, tool="claude", session_id="", owner="bot:Lead")
    args.update(receiver="bot:Lead", handoff=True, questions_clear=True, windows_clear=True)
    assert context.stall(status, context.Request(**args, orca_session="worker")) == "restart"


def test_a_reread_that_shows_another_live_agent_never_lends_it_the_ended_turn(sleeps):
    """Bug: while recovery waits, the sender loses its terminal and another agent in the same
    workspace becomes the only live one, so its ended turn passed as the sender's."""
    first = _turn("working")
    first["result"]["worktrees"][0]["agents"][0]["orcaSessionId"] = "sender"
    later = _turn("done")
    later["result"]["worktrees"][0]["agents"][0]["orcaSessionId"] = "another"
    args = dict(workspace=WORKSPACE, tool="codex", session_id=SESSION, owner=ROUTE)
    args.update(receiver=ROUTE, handoff=True, questions_clear=True, windows_clear=True)
    request = context.Request(**args)
    assert context.settle(readings()[0], first, lambda: later, request) == "unknown-agent"
    for unbound in (None, " ", {"invalid": True}):
        first["result"]["worktrees"][0]["agents"][0]["orcaSessionId"] = unbound
        later["result"]["worktrees"][0]["agents"][0]["orcaSessionId"] = unbound
        assert context.settle(readings()[0], first, lambda: later, request) == "unknown-agent"
