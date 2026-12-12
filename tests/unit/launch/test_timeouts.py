"""A failed inspection must not authorize another worker or expose its command line."""

from contextlib import nullcontext
from pathlib import Path
import subprocess
from types import SimpleNamespace

import pytest

from slopmeister.claims import lifecycle
from slopmeister.launch import confirm, issue, kickoff, target, workspace
from slopmeister.launch.model import Delivery, Launch, Stop
from slopmeister.threads import occupants


def timeout(argv, **options):
    raise subprocess.TimeoutExpired([*argv, "private-kickoff"], options.get("timeout", 0))


@pytest.mark.parametrize(
    "operation,name",
    [
        (lambda launch: target.name_lookup(launch), "pgrep"),
        (lambda launch: kickoff._fetched(["gh", "issue", "view"], None, "failed"), "gh"),
        (lambda launch: workspace.git(Path("/repo"), "rev-parse", "HEAD"), "git"),
        (lambda launch: confirm._registered(launch, 12), "claude"),
    ],
)
def test_timeout_names_command_without_argv(monkeypatch, operation, name):
    monkeypatch.setattr(subprocess, "run", timeout)
    launch = Launch("fixture", "worker", "/repo", claude_bin="claude")
    with pytest.raises((Stop, occupants.CensusError)) as failure:
        operation(launch)
    assert name in str(failure.value) and "timed out" in str(failure.value)
    assert "private-kickoff" not in str(failure.value)


def test_failed_process_lookup_does_not_authorize_a_launch(monkeypatch):
    monkeypatch.setattr(
        subprocess, "run", lambda argv, **_: subprocess.CompletedProcess(argv, 2, "", "")
    )
    with pytest.raises(occupants.CensusError, match="pgrep"):
        target.name_lookup(Launch("fixture", "worker", "/repo"))


def test_worktree_timeout_names_partial_state_and_manual_recovery(monkeypatch, tmp_path):
    monkeypatch.setattr(workspace, "git", lambda *args: subprocess.CompletedProcess(args, 0, ""))
    monkeypatch.setattr(workspace, "_refuse_existing", lambda _: None)
    monkeypatch.setattr(workspace, "trust_check", lambda _: None)
    monkeypatch.setattr(subprocess, "run", timeout)
    launch = Launch("fixture", "worker", str(tmp_path), repo=tmp_path)
    with pytest.raises(Stop) as failure:
        workspace.add_worktree(launch)
    message = str(failure.value)
    assert str(tmp_path / ".worktrees/worker") in message and "branch worker" in message
    assert "initializing lock" in message and "unlock/remove" in message


def test_failed_bind_signature_preserves_worker_guidance(monkeypatch):
    def failed(pid):
        raise occupants.CensusError("ps inspection timed out")

    monkeypatch.setattr(occupants, "signature", failed)
    run = SimpleNamespace(receipt=lambda: (Path("/receipt"), {}))
    monkeypatch.setattr(lifecycle, "_resolve", lambda *args, **kwargs: run)
    monkeypatch.setattr(lifecycle, "locked", lambda *args: nullcontext(run))
    launch = Launch("fixture", "worker", "/repo", claim_managed=True)
    with pytest.raises(Stop, match="claim unconfirmed; preserve the worker") as stopped:
        issue.bind(launch, Delivery(123, "/evidence", "session"))
    assert "ps inspection timed out" in str(stopped.value)


@pytest.mark.parametrize("stage,name", [("lookup", "pgrep"), ("arguments", "ps"), ("cwd", "lsof")])
def test_failed_confirmation_keeps_the_live_session_warning(monkeypatch, stage, name):
    def failed(*_):
        raise occupants.CensusError(f"{name} inspection timed out")

    monkeypatch.setattr(confirm, "_pgrep", lambda _: [123])
    monkeypatch.setattr(occupants, "process_text", lambda *_: "codex --no-daemon -C /worker")
    monkeypatch.setattr(occupants, "cwd", lambda _: "/worker")
    if stage == "lookup":
        monkeypatch.setattr(confirm, "_pgrep", failed)
    else:
        monkeypatch.setattr(occupants, "process_text" if stage == "arguments" else "cwd", failed)
    launch = Launch("fixture", "worker", "/repo", tool="codex", wt=Path("/worker"))
    with pytest.raises(Stop, match="session may already be live") as failure:
        confirm.process(launch)
    assert f"{name} inspection timed out" in str(failure.value)


def test_failed_bind_context_timeout_preserves_worker_guidance(monkeypatch):
    """Git can time out after delivery while resolving the saved claim context."""

    def failed(*args, **kwargs):
        raise subprocess.TimeoutExpired(["git", "rev-parse"], 30)

    monkeypatch.setattr(lifecycle, "_resolve", failed)
    launch = Launch("fixture", "worker", "/repo", claim_managed=True)
    with pytest.raises(Stop, match="claim unconfirmed; preserve the worker") as stopped:
        issue.bind(launch, Delivery(123, "/evidence", "session"))
    assert "timed out" in str(stopped.value)
