"""The recovery owner reopens a stopped conversation with its full launch line."""

import shlex
import uuid

import pytest

from slopmeister.launch import account_resume
from slopmeister.session import launch_identity
from slopmeister.session import repositories as saved
from tests.integration.launch.helpers import declare, launch, machine, target
from tests.support.repos import git


def _stopped(tmp_path, monkeypatch, tool="claude"):
    """A first launch whose plain resume the hook stopped. Returns world, args, workspace, id."""
    world = machine(tmp_path)
    world.env["PLOT_DECLARATIONS"] = str(
        declare(tmp_path / "declared", "example-client", "inject", unattended="true")
    )
    repo = target(tmp_path / "repo")
    args = [str(repo), "example-client", "example-client-worker", "--tool", tool]
    launch(world, *args)
    workspace = (repo / ".worktrees/example-client-worker").resolve()
    session = str(uuid.uuid4())
    monkeypatch.setenv("HOME", world.env["HOME"])
    launch_identity.write(workspace, ("example-client-worker", tool, session))
    account_resume.write_stop(workspace, launch_identity.read(workspace))
    return world, args, workspace, session


def _line(output: str) -> list[str]:
    lines = output.splitlines()
    return shlex.split(lines[lines.index("plot-session: launch skipped (PLOT_SESSION_NO_LAUNCH), "
                                         "launch line:") + 1])  # fmt: skip


def test_resume_reopens_the_conversation_with_the_full_launch_line(tmp_path, monkeypatch):
    world, args, workspace, session = _stopped(tmp_path, monkeypatch)
    kickoff = world.state / "example-client-worker.md"
    original = kickoff.read_bytes()
    first = _line(launch(world, *args[:3], "--redispatch", "--resume", session, kickoff="").stdout)
    tokens = first[first.index("--remote-control=example-client-worker") :]
    assert tokens[tokens.index("--resume") + 1] == session and "--session-id" not in tokens
    for flag in ("-n", "--strict-mcp-config", "--append-system-prompt-file", "--settings"):
        assert flag in tokens, flag
    assert tokens[tokens.index("--settings") + 1] == str(workspace / ".claude/access-settings.json")
    assert "--dangerously-skip-permissions" in tokens
    assert f"SLOPMEISTER_SESSION_WORKSPACE={workspace}" in first
    notice = tokens[tokens.index("--") + 1]
    assert notice.startswith("The launcher reopened this conversation") and "Restart " in notice
    # Stdin carried no kickoff, the original brief stays, and the stop stays reported until a
    # confirmed start, so a failed relaunch never hides the stopped worker.
    assert kickoff.read_bytes() == original
    assert launch_identity.read(workspace, "claude")["session_id"] == session
    assert account_resume.stopped_path(workspace).exists()


@pytest.mark.parametrize(
    ("extra", "message"),
    [
        (["--resume", "{session}"], "--resume requires --redispatch of a Claude worker"),
        (["--redispatch", "--resume", "not-a-uuid"], "takes the stopped session id"),
        (["--redispatch", "--resume", ""], "takes the stopped session id"),
        (["--redispatch", "--resume", "{session}", "--note", "x.md"], "excludes a kickoff source"),
        (["--redispatch", "--resume", "{other}"], "it must be {other} and needs-redispatch"),
    ],
)
def test_resume_refuses_another_conversation_or_mode(tmp_path, monkeypatch, extra, message):
    world, args, _, session = _stopped(tmp_path, monkeypatch)
    names = {"session": session, "other": str(uuid.uuid4())}
    extra = [value.format(**names) for value in extra]
    result = launch(world, *args[:3], *extra, ok=False)
    assert message.format(**names) in result.stderr


def test_resume_refuses_without_a_stop_and_for_codex(tmp_path, monkeypatch):
    world, args, workspace, session = _stopped(tmp_path, monkeypatch)
    account_resume.clear(workspace)
    result = launch(world, *args[:3], "--redispatch", "--resume", session, ok=False)
    assert "its launch configuration is absent" in result.stderr
    codex = launch(world, *args, "--redispatch", "--resume", session, "--tool", "codex", ok=False)
    assert "--resume requires --redispatch of a Claude worker" in codex.stderr


def test_resume_of_a_worktree_on_another_branch_follows_the_recovery_route(tmp_path, monkeypatch):
    """Bug: a worker that switched to a branch its remote accepts could never be resumed."""
    world, args, workspace, session = _stopped(tmp_path, monkeypatch)
    git(workspace, "switch", "-qc", "fix/topic")
    git(workspace, "commit", "-q", "--allow-empty", "-m", "Keep this work")
    work = git(workspace, "rev-parse", "HEAD").strip()
    resume = [*args[:3], "--redispatch", "--resume", session]
    refused = launch(world, *resume, ok=False)
    assert "must have branch example-client-worker" in refused.stderr
    assert "recovery.md, Another branch checked out" in refused.stderr
    worker = "refs/heads/example-client-worker"
    old = git(workspace, "show-ref", "--verify", "--hash", worker).strip()
    git(workspace, "merge-base", "--is-ancestor", old, "HEAD")
    git(workspace, "update-ref", worker, "HEAD", old)
    git(workspace, "switch", "-q", "example-client-worker")
    line = _line(launch(world, *resume, "--push-branch", args[0], "fix/topic", kickoff="").stdout)
    assert line[line.index("--resume") + 1] == session
    assert git(workspace, "rev-parse", "refs/heads/example-client-worker").strip() == work
    assert saved.read(workspace)["ship_target"]["push"] == "fix/topic"
