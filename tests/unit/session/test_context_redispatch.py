"""Context recovery must refuse unsafe observations before a launcher is considered."""

import copy
from dataclasses import replace
import json

import pytest

from slopmeister.session import context_redispatch as context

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
                    "agents": [
                        {
                            "agentType": "codex",
                            "state": "done",
                            "agentWait": None,
                            "hasLivePty": True,
                            "orcaSessionId": "worker",
                            "updatedAt": 2000,
                        }
                    ],
                }
            ],
        },
    }
    return meter, status


def verify(meter=None, status=None, **changes):
    original_meter, original_status = readings()
    args = context.Request(
        workspace=WORKSPACE,
        tool="codex",
        session_id=SESSION,
        owner=ROUTE,
        receiver=ROUTE,
        handoff=True,
        questions_clear=True,
        windows_clear=True,
    )
    return context.verify(
        original_meter if meter is None else meter,
        original_status if status is None else status,
        replace(args, **changes),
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
    monkeypatch.setattr(context, "observe", lambda host, request: readings())
    argv = ["verify", "--workspace", WORKSPACE, "--tool", "codex", "--session-id", SESSION]
    argv += ["--questions-clear", "--windows-clear", "--handoff-checked", "--owner-run", "bot:Lead"]
    assert context.main([*argv, "--self-run", "bot:Lead"]) == 0
    assert json.loads(capsys.readouterr().out) == {"action": "redispatch"}
    assert context.main([*argv, "--self-run", "bot:Dispatcher"]) == 1
    assert json.loads(capsys.readouterr().out) == {"action": "wrong-recovery-owner"}


@pytest.mark.parametrize("tool", ["codex", "agy"])
@pytest.mark.parametrize("session", [None, ""])
def test_verify_without_a_session_id_names_no_session(tool, session):
    """Bug: the shared meter match read a missing session as any session, so verify without
    --session-id redispatched the one session in the workspace."""
    meter = readings()[0] if tool == "codex" else {"session": "", "compactions": 3, "live": True}
    assert verify(meter, tool=tool, session_id=session) == "unknown-session"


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


def test_a_dead_agent_beside_the_live_worker_is_not_a_second_agent():
    """Bug: Orca keeps a dead agent row in the workspace next to the worker's live one, so
    recovery refused the worker as unknown-agent. Two live agents still refuse."""
    meter, status = readings()
    agents = status["result"]["worktrees"][0]["agents"]
    agents.insert(
        0, dict(agents[0], state="working", agentWait={}, hasLivePty=None, updatedAt=1000)
    )
    assert verify(meter, status) == "redispatch"
    agents.append(dict(agents[1]))
    assert verify(meter, status) == "unknown-agent"


@pytest.mark.parametrize(
    "updated,live",
    [(2000, 2000), (3000, 2000), (None, 2000), (0, 2000), (1.5, 2000), (1000, 1e300)],
)
def test_a_dead_agent_updated_since_the_live_one_may_be_the_sender(updated, live):
    """Bug: the sender's terminal died after it ended its turn, and the meter gave its newest
    log to another live agent of the tool, whose ended turn then passed as the sender's."""
    meter, status = readings()
    agents = status["result"]["worktrees"][0]["agents"]
    agents[0]["updatedAt"] = live
    agents.insert(0, dict(agents[0], hasLivePty=None, updatedAt=updated))
    assert verify(meter, status) == "unknown-agent"
    agents[0]["agentType"] = "claude"
    assert verify(meter, status) == "redispatch"
    for unnamed in (None, "", {}):
        agents[0]["agentType"] = unnamed
        assert verify(meter, status) == "unknown-agent"
    agents[0].update(agentType="claude", hasLivePty="true")
    assert verify(meter, status) == "unknown-agent"
    agents[0]["hasLivePty"] = False
    assert verify(meter, status) == "redispatch"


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


def test_inspect_counts_through_the_owner_meter_and_keeps_identity_when_unknown(
    tmp_path, monkeypatch
):
    """Bug: the worker counted its own native log while its owner read the Context Meter, so
    the two sides could disagree, and an unknown count lost the identity recovery reads."""
    workspace = tmp_path / "example-worker"
    workspace.mkdir()
    identity = dict(task="example-worker", tool="codex", session_id=SESSION)
    monkeypatch.setattr(context.launch_identity, "read", lambda _path: identity)
    meter, _status = readings()
    monkeypatch.setattr(context.context_meter, "read", lambda host: meter)
    found = context.inspect(workspace, questions_clear=True, windows_clear=True)
    assert found == {**identity, "compactions": 3, "action": "request"}
    meter["sessions"][0]["sessionId"] = SESSION[:-1] + "2"
    found = context.inspect(workspace, questions_clear=True, windows_clear=True)
    assert found == {
        **identity,
        "compactions": None,
        "reason": "unknown-session",
        "action": "unknown",
    }


def test_context_failure_reports_only_static_causes(tmp_path, monkeypatch, capsys):
    def fail(*args, **kwargs):
        raise context.ObservationError("unknown task notes")

    monkeypatch.setattr(context, "inspect", fail)
    assert context.main(["inspect", "--workspace", str(tmp_path)]) == 1
    assert json.loads(capsys.readouterr().out) == {
        "action": "unknown",
        "reason": "unknown task notes",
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
    monkeypatch.setattr(context, "observe", lambda host, request: (meter, status))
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


def test_the_status_read_resolves_orca_through_the_shared_resolver(monkeypatch):
    """Bug: the read named a removed constant, so every live verify and stall was unknown."""
    seen = []
    monkeypatch.setattr(context.prompt_record, "orca", lambda: "/example/orca")
    monkeypatch.setattr(
        context.process_tree, "capture", lambda argv: seen.append(argv) or b'{"ok": true}'
    )
    assert context._status("agent-host") == {"ok": True}
    assert seen == [
        [
            "/example/orca",
            "worktree",
            "ps",
            "--environment",
            "agent-host",
            "--limit",
            "10000",
            "--json",
            "--agent-wait",
        ]
    ]
    monkeypatch.setattr(context.prompt_record, "orca", lambda: None)
    with pytest.raises(context.ObservationError, match="Orca CLI unavailable"):
        context._status(None)


def test_agy_counts_from_its_host_store_and_lives_by_its_process_table(tmp_path, monkeypatch):
    """Bug: agy writes no log the Context Meter reads and Orca names it antigravity with no live
    terminal, so no agy worker could be counted or verified for recovery."""
    _meter, status = readings()
    agent = status["result"]["worktrees"][0]["agents"][0]
    agent.update(agentType="antigravity", hasLivePty=None)
    record = {"session": SESSION, "compactions": 3, "live": True}
    assert verify(record, status, tool="agy") == "redispatch"
    assert verify(dict(record, live=False), status, tool="agy") == "unknown-agent"
    assert verify(dict(record, compactions=2), status, tool="agy") == "below-threshold"
    assert verify(dict(record, compactions=None), status, tool="agy") == "unknown-figures"
    assert verify(dict(record, session=SESSION[:-1] + "2"), status, tool="agy") == (
        "unknown-session"
    )
    assert verify({}, status, tool="agy") == "unknown-session"
    # A dead agy row beside the live one leaves two possible senders.
    status["result"]["worktrees"][0]["agents"].append(dict(agent))
    assert verify(record, status, tool="agy") == "unknown-agent"
    workspace = tmp_path / "example-worker"
    workspace.mkdir()
    identity = dict(task="example-worker", tool="agy", session_id=SESSION)
    monkeypatch.setattr(context.launch_identity, "read", lambda _path: identity)
    monkeypatch.setattr(context.worker_status_activity, "agy", lambda _path: record)
    found = context.inspect(workspace, questions_clear=True, windows_clear=True)
    assert found == {**identity, "compactions": 3, "action": "request"}
