"""Context recovery must refuse unsafe observations before a launcher is considered."""

import copy
import json

import pytest

from slopmeister.session import context_redispatch as context
from slopmeister.session import process_tree

SESSION = "00000000-0000-4000-8000-000000000001"
WORKSPACE = "/scratch/example-worker"
ROUTE = "run:run_example"


def readings():
    meter = dict(
        schema=1,
        available=True,
        complete=True,
        live=True,
        malformed=0,
        sessions=[
            {
                "client": "codex",
                "sessionId": SESSION,
                "workspace": "example-worker",
                "model": "example-model",
                "context": {"current": 100, "peak": 300, "window": 1000},
                "compactions": {"count": 3},
            }
        ],
    )
    status = {
        "ok": True,
        "result": {
            "truncated": False,
            "worktrees": [
                {
                    "path": WORKSPACE,
                    "agents": [{"agentType": "codex", "state": "done", "agentWait": None}],
                }
            ],
        },
    }
    return meter, status


def verify(meter=None, status=None, **changes):
    original_meter, original_status = readings()
    args = dict(
        workspace=WORKSPACE,
        tool="codex",
        session_id=SESSION,
        owner=ROUTE,
        receiver=ROUTE,
        handoff=True,
        questions_clear=True,
        windows_clear=True,
    )
    args.update(changes)
    return context.verify(
        original_meter if meter is None else meter,
        original_status if status is None else status,
        context.Request(**args),
    )


def test_three_compactions_request_once_after_safe_handoff():
    assert context.worker_action(2, False, True, True) == "continue"
    assert context.worker_action(3, False, True, True) == "request"
    assert context.worker_action(4, True, True, True) == "already-requested"
    assert context.worker_action(None, False, True, True) == "unknown"
    assert context.worker_action(3, False, False, True) == "protected"
    assert context.worker_action(3, False, True, False) == "protected"


def test_a_bot_runs_the_redispatch_of_its_own_worker_from_the_cli(monkeypatch, capsys):
    """Bug: a managed worker's request needs a second hop through the Mac dispatcher, or a bot
    that receives a request for another owner's worker still acts on it."""
    monkeypatch.setattr(context, "observe", lambda host: readings())
    argv = ["verify", "--workspace", WORKSPACE, "--tool", "codex", "--session-id", SESSION]
    argv += ["--questions-clear", "--windows-clear", "--handoff-checked", "--owner-run", "bot:Lead"]
    assert context.main([*argv, "--self-run", "bot:Lead"]) == 0
    assert json.loads(capsys.readouterr().out) == {"action": "redispatch"}
    assert context.main([*argv, "--self-run", "bot:Dispatcher"]) == 1
    assert json.loads(capsys.readouterr().out) == {"action": "wrong-recovery-owner"}


def test_only_the_recovery_owner_can_launch_its_current_session():
    """Bug: a request that reached a session other than its owner is passed on or launched."""
    assert verify() == "redispatch"
    assert verify(owner="run:run_manager") == "wrong-recovery-owner"
    assert verify(owner="bot:Lead", receiver="bot:Dispatcher") == "wrong-recovery-owner"
    assert verify(owner="bot:Dispatcher", receiver="bot:Lead") == "wrong-recovery-owner"
    assert verify(owner="bot:Lead", receiver="bot:Lead") == "redispatch"
    assert verify(owner="bot:Lead", receiver="bot:Lead", questions_clear=False) == (
        "question-not-clear"
    )
    assert verify(owner="bot:Lead", receiver="bot:Lead", session_id=SESSION[:-1] + "2") == (
        "unknown-session"
    )


def test_the_mac_dispatcher_still_recovers_an_unmanaged_worker():
    assert verify(owner="bot:Dispatcher", receiver="bot:Dispatcher") == "redispatch"
    assert verify(owner="bot:Dispatcher; rm", receiver="bot:Dispatcher; rm") == "unknown-route"


def test_empty_duplicate_workspace_registration_is_not_a_second_agent():
    meter, status = readings()
    status["result"]["worktrees"].append({"path": WORKSPACE, "agents": []})
    assert verify(meter, status) == "redispatch"
    status["result"]["worktrees"].append(copy.deepcopy(status["result"]["worktrees"][0]))
    assert verify(meter, status) == "unknown-agent"


@pytest.mark.parametrize(
    "change,reason",
    [
        ({"handoff": False}, "handoff-not-verified"),
        ({"questions_clear": False}, "question-not-clear"),
        ({"windows_clear": False}, "window-not-clear"),
        ({"owner": "", "receiver": ""}, "unknown-route"),
        ({"receiver": ""}, "wrong-recovery-owner"),
    ],
)
def test_unverified_saved_state_never_becomes_recovery_authority(change, reason):
    assert verify(**change) == reason


@pytest.mark.parametrize("bad", [None, True, -1, "3", 3.5])
def test_unknown_compaction_count_is_not_a_candidate(bad):
    meter, status = readings()
    meter["sessions"][0]["compactions"]["count"] = bad
    assert verify(meter, status) == "unknown-figures"


@pytest.mark.parametrize(
    "mutation,reason",
    [
        (lambda m, s: m.update(available=False), "unavailable-meter"),
        (lambda m, s: m.update(live=False), "unavailable-meter"),
        (lambda m, s: m.update(complete=False), "unavailable-meter"),
        (lambda m, s: m.update(malformed=1), "unavailable-meter"),
        (lambda m, s: m["sessions"][0]["context"].update(current=None), "unknown-figures"),
        (lambda m, s: m["sessions"].append(copy.deepcopy(m["sessions"][0])), "unknown-session"),
        (lambda m, s: s.update(ok=False), "unavailable-host"),
        (lambda m, s: s["result"].update(truncated=True), "unavailable-host"),
        (
            lambda m, s: s["result"]["worktrees"][0]["agents"][0].update(state="working"),
            "turn-not-ended",
        ),
        (lambda m, s: s["result"]["worktrees"][0]["agents"][0].pop("agentWait"), "wait-not-clear"),
        (
            lambda m, s: s["result"]["worktrees"][0]["agents"][0].update(agentWait={}),
            "wait-not-clear",
        ),
    ],
)
def test_real_observation_refusal_boundaries(mutation, reason):
    meter, status = readings()
    mutation(meter, status)
    assert verify(meter, status) == reason


@pytest.mark.parametrize("tool", ["claude", "codex"])
def test_native_metadata_counts_only_this_main_session(tmp_path, tool):
    identity = dict(tool=tool, session_id=SESSION, workspace=WORKSPACE)
    if tool == "codex":
        records = [
            {"type": "session_meta", "payload": {"id": SESSION, "cwd": WORKSPACE}},
            *[{"type": "compacted", "payload": {}} for _ in range(3)],
        ]
    else:
        records = [
            {
                "sessionId": SESSION,
                "cwd": WORKSPACE,
                "type": "system",
                "subtype": "compact_boundary",
            }
            for _ in range(3)
        ]
        records.append({"isSidechain": True, "type": "system", "subtype": "compact_boundary"})
    path = tmp_path / "session.jsonl"
    path.write_text("".join(json.dumps(r) + "\n" for r in records))
    assert context.compactions(path, identity) == 3
    path.write_text(path.read_text() + "{unfinished")
    with pytest.raises(ValueError, match="unknown native record"):
        context.compactions(path, identity)


def test_native_identity_and_symlink_cannot_select_another_log(tmp_path):
    path = tmp_path / "session.jsonl"
    path.write_text(
        json.dumps({"type": "session_meta", "payload": {"id": SESSION, "cwd": "/other"}})
    )
    identity = dict(tool="codex", session_id=SESSION, workspace=WORKSPACE)
    with pytest.raises(ValueError, match="native identity mismatch"):
        context.compactions(path, identity)
    link = tmp_path / "link.jsonl"
    link.symlink_to(path)
    with pytest.raises(OSError):
        context.compactions(link, identity)


@pytest.mark.parametrize("tool", ["claude", "codex"])
def test_large_native_logs_keep_large_compaction_records(tmp_path, tool):
    """Real sessions exceed 64 MiB before recovery, including multi-MiB records."""
    identity = dict(tool=tool, session_id=SESSION, workspace=WORKSPACE)
    if tool == "codex":
        header = {"type": "session_meta", "payload": {"id": SESSION, "cwd": WORKSPACE}}
        compact = {"type": "compacted", "payload": {}}
    else:
        header = dict(sessionId=SESSION, cwd=WORKSPACE, type="user")
        compact = dict(sessionId=SESSION, cwd=WORKSPACE, type="system", subtype="compact_boundary")
    padding = "x" * (5 * 1024 * 1024)
    output = json.dumps({"type": "tool-output", "content": padding}) + "\n"
    path = tmp_path / "large.jsonl"
    with path.open("w") as stream:
        stream.write(json.dumps(header) + "\n")
        for _ in range(14):
            stream.write(output)
        stream.write(json.dumps({**compact, "content": padding}) + "\n")
        for _ in range(2):
            stream.write(json.dumps(compact) + "\n")
    assert path.stat().st_size > 64 * 1024 * 1024
    assert context.compactions(path, identity) == 3


def test_native_read_budget_and_record_limit_refuse_with_a_safe_cause(tmp_path, monkeypatch):
    path = tmp_path / "session.jsonl"
    identity = dict(tool="codex", session_id=SESSION, workspace=WORKSPACE)
    path.write_text(
        json.dumps({"type": "session_meta", "payload": {"id": SESSION, "cwd": WORKSPACE}})
    )
    clock = iter((0, context.TIMEOUT + 1))
    with monkeypatch.context() as patch:
        patch.setattr(context.time, "monotonic", lambda: next(clock))
        with pytest.raises(ValueError, match="native log read timed out"):
            context.compactions(path, identity)
    path.write_text(json.dumps({"type": "compacted", "payload": {"message": "x" * 1024}}))
    monkeypatch.setattr(context, "MAX_LINE_BYTES", 256)
    with pytest.raises(ValueError, match="native record exceeds size limit"):
        context.compactions(path, identity)


def test_context_failure_reports_only_static_causes(tmp_path, monkeypatch, capsys):
    def fail(*args, **kwargs):
        raise context.ObservationError("native log read timed out")

    monkeypatch.setattr(context, "inspect", fail)
    assert context.main(["inspect", "--workspace", str(tmp_path)]) == 1
    assert json.loads(capsys.readouterr().out) == {
        "action": "unknown",
        "reason": "native log read timed out",
    }

    def external_failure(*args, **kwargs):
        raise ValueError("private external data must not appear")

    monkeypatch.setattr(context, "inspect", external_failure)
    assert context.main(["inspect", "--workspace", str(tmp_path)]) == 1
    assert json.loads(capsys.readouterr().out) == {
        "action": "unknown",
        "reason": "context observation unavailable",
    }


@pytest.mark.parametrize("spelling", ["example-worker", "link", "different"])
def test_local_verify_uses_resolved_workspace(tmp_path, monkeypatch, capsys, spelling):
    real = tmp_path / "example-worker"
    real.mkdir()
    (tmp_path / "link").symlink_to(real)
    monkeypatch.chdir(tmp_path)
    meter, status = readings()
    status["result"]["worktrees"][0]["path"] = str(real)
    monkeypatch.setattr(context, "observe", lambda host: (meter, status))
    code = context.main(
        [
            "verify",
            "--workspace",
            spelling,
            "--tool",
            "codex",
            "--session-id",
            SESSION,
            "--owner-run",
            ROUTE,
            "--self-run",
            ROUTE,
            "--handoff-checked",
            "--questions-clear",
            "--windows-clear",
        ]
    )
    assert (code == 0) == (spelling != "different")
    assert json.loads(capsys.readouterr().out)["action"] == (
        "unknown-session" if spelling == "different" else "redispatch"
    )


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
    monkeypatch.setattr(context, "observe", lambda host: (readings()[0], _turn("working")))
    monkeypatch.setattr(context, "_status", lambda host: _turn("done"))
    argv = ["verify", "--workspace", WORKSPACE, "--tool", "codex", "--session-id", SESSION]
    argv += ["--questions-clear", "--windows-clear", "--handoff-checked", "--owner-run", ROUTE]
    assert context.main([*argv, "--self-run", ROUTE, "--host", "linux"]) == 0
    assert json.loads(capsys.readouterr().out) == {"action": "redispatch"} and sleeps == [5]
