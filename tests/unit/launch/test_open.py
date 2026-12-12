"""Where a prepared launch opens: an Orca terminal, or a printed line for any terminal."""

import json
from pathlib import Path
import subprocess

import pytest

from slopmeister.errors import SlopmeisterError
from slopmeister.launch import cli, confirm
from slopmeister.launch import model as launch_model
from slopmeister.launch.model import Launch, Stop


class Seam:
    """The Orca seam as the launcher sees it, recording every call."""

    def __init__(self, ready=True, handle="term_1", named=True, create_errors=()):
        self.state = {"ready": ready, "handle": handle, "named": named}
        self.create_errors = list(create_errors)
        self.calls: list[tuple] = []

    def ready(self):
        self.calls.append(("ready",))
        return self.state["ready"]

    def register(self, repo, folder=False):
        self.calls.append(("register", repo, folder))

    def create(self, workspace, title, command):
        self.calls.append(("create", workspace, title, command))
        if self.create_errors:
            raise SlopmeisterError(self.create_errors.pop(0))
        return self.state["handle"]

    def name(self, workspace, display, issue):
        self.calls.append(("name", workspace, display, issue))
        return self.state["named"]


def _open_and_join(launch: Launch) -> None:
    naming = cli._open(launch)
    if naming is not None:
        naming.join()


@pytest.fixture
def seam(monkeypatch, tmp_path):
    monkeypatch.setenv("PLOT_SESSION_STATE_DIR", str(tmp_path))

    def install(**state):
        fake = Seam(**state)
        for method in ("ready", "register", "create", "name"):
            monkeypatch.setattr(cli.terminal, method, getattr(fake, method))
        return fake

    return install


def _worktree(tmp_path: Path, **fields) -> Launch:
    wt = tmp_path / "repo/.worktrees/example-client-a"
    return Launch(
        "example-client", "example-client-a", "/repo", repo=tmp_path / "repo", wt=wt, **fields
    )


def test_unreachable_orca_stops_before_anything_opens(seam, tmp_path, capsys):
    """Bug: an unreachable Orca printed a line to paste, or the caller believed a launch began."""
    fake = seam(ready=False)
    launch = _worktree(tmp_path)
    with pytest.raises(Stop, match="Orca is unreachable") as stopped:
        _open_and_join(launch)
    assert fake.calls == [("ready",)]
    assert not launch.open_attempted
    assert "workstation skill" in stopped.value.text
    assert "/bin/zsh -l" not in stopped.value.text + capsys.readouterr().out


def test_worktree_opens_named_with_its_issue_and_records_the_handle(seam, tmp_path, capsys):
    """Happy-path worktree checks readiness, skips register, opens directly, and names."""
    fake = seam()
    launch = _worktree(tmp_path, issue_id="999")
    _open_and_join(launch)
    line = f" /bin/zsh -l '{tmp_path}/example-client-a.command'"
    assert fake.calls == [
        ("ready",),
        ("create", launch.wt, "example-client-a", line),
        ("name", launch.wt, "example-client-a", "999"),
    ]
    assert launch.orca_file.read_text() == "term_1\n"
    said = capsys.readouterr()
    assert said.out == "plot-session: Orca terminal term_1 opened, confirming delivery by polling\n"
    assert said.err == ""


def test_selector_not_found_registers_once_before_retrying(seam, tmp_path):
    """A new or unregistered worktree triggers one register() call, then retries create."""
    fake = seam(create_errors=["selector_not_found"])
    launch = _worktree(tmp_path, issue_id="999")
    _open_and_join(launch)
    line = f" /bin/zsh -l '{tmp_path}/example-client-a.command'"
    assert fake.calls == [
        ("ready",),
        ("create", launch.wt, "example-client-a", line),
        ("register", tmp_path / "repo", False),
        ("create", launch.wt, "example-client-a", line),
        ("name", launch.wt, "example-client-a", "999"),
    ]
    assert launch.orca_file.read_text() == "term_1\n"


def test_directory_session_opens_in_its_own_folder_workspace(seam, tmp_path):
    """Bug: every directory session's tab sat under the one Slopmeister checkout in Orca."""
    fake = seam()
    real = tmp_path / "sessions/example-client-a"
    launch = Launch(
        "example-client",
        "example-client-a",
        "",
        wt=tmp_path / "x/../sessions/example-client-a",
        claude_wt=real,
        issue_id="7",
    )
    _open_and_join(launch)
    line = f" /bin/zsh -l '{tmp_path}/example-client-a.command'"
    assert fake.calls == [
        ("ready",),
        ("register", real, True),
        ("create", real, "example-client-a", line),
        ("name", real, "example-client-a", ""),
    ]


def test_failed_name_still_reaches_delivery(seam, tmp_path, capsys):
    """Bug: a naming failure over a live session reported failure and invited a relaunch."""
    seam(named=False)
    launch = _worktree(tmp_path)
    _open_and_join(launch)
    assert "did not take the workspace name, continuing" in capsys.readouterr().err
    assert launch.orca_file.read_text() == "term_1\n"


def test_lost_create_reply_polls_instead_of_printing_a_second_line(seam, tmp_path, capsys):
    """Bug: a create that opened the tab but lost its reply printed a line, two agents ran."""
    seam(handle=None)
    launch = _worktree(tmp_path)
    _open_and_join(launch)
    said = capsys.readouterr()
    assert "polling for the session anyway" in said.err
    assert "/bin/zsh -l" not in said.out
    assert not launch.orca_file.exists()


def test_orca_launch_keeps_the_short_wait(monkeypatch, tmp_path):
    """Bug: a failed Orca launch sat ten minutes before saying so."""
    polls = []
    monkeypatch.setattr(launch_model, "pause", polls.append)
    monkeypatch.setattr(confirm, "_pids", lambda launch: [])
    with pytest.raises(Stop, match="appeared within 20s") as stop:
        confirm._one_pid(_worktree(tmp_path))
    assert round(sum(polls), 6) == confirm.PROCESS_POLL and polls[0] < 1
    # Bug: a slow tab plus a printed runnable line started two agents for one session.
    assert "/bin/zsh -l" not in stop.value.text and "--redispatch" in stop.value.text


@pytest.mark.parametrize(
    ("reply", "reason"),
    [
        (
            json.dumps(
                {
                    "ok": False,
                    "error": {
                        "code": "runtime_unavailable",
                        "message": "COMMAND_CONTENT KICKOFF_CONTENT",
                    },
                }
            ),
            "runtime_unavailable",
        ),
        (
            json.dumps(
                {
                    "ok": False,
                    "error": {
                        "code": "permission_denied",
                        "message": "COMMAND_CONTENT KICKOFF_CONTENT",
                    },
                }
            ),
            "permission_denied",
        ),
        (subprocess.TimeoutExpired(["orca", "COMMAND_CONTENT KICKOFF_CONTENT"], 30), "timeout"),
        ("COMMAND_CONTENT KICKOFF_CONTENT", "unreadable_reply"),
        (OSError("COMMAND_CONTENT KICKOFF_CONTENT"), "execution_failed"),
        (json.dumps({"ok": True, "result": {"terminal": "KICKOFF_CONTENT"}}), "unreadable_reply"),
        (json.dumps({"ok": False, "error": {"code": "bad\nKICKOFF_CONTENT"}}), "unreadable_reply"),
        (json.dumps({"ok": False, "error": ["KICKOFF_CONTENT"]}), "unreadable_reply"),
        ("[]", "unreadable_reply"),
    ],
)
def test_create_failure_prints_one_safe_reason_and_keeps_polling(
    reply, reason, monkeypatch, tmp_path, capsys
):
    calls = []

    def run(args, **_):
        calls.append(args)
        if isinstance(reply, Exception):
            raise reply
        return subprocess.CompletedProcess(args, 1, reply, "COMMAND_CONTENT KICKOFF_CONTENT")

    monkeypatch.setenv("PLOT_SESSION_STATE_DIR", str(tmp_path))
    monkeypatch.setattr(cli.terminal, "ready", lambda: True)
    monkeypatch.setattr(cli.terminal, "register", lambda _: None)
    monkeypatch.setattr(cli.terminal.subprocess, "run", run)
    launch = _worktree(tmp_path)
    cli._open(launch)
    said = capsys.readouterr()
    assert reason in said.err and "polling for the session anyway" in said.err
    assert len(said.err.splitlines()) == 1 and said.out == ""
    assert "COMMAND_CONTENT" not in said.err and "KICKOFF_CONTENT" not in said.err
    assert launch.open_attempted and not launch.orca_file.exists()
    assert len(calls) == 1 and calls[0][1:3] == ["terminal", "create"]


@pytest.mark.parametrize("recovers", [True, False])
def test_selector_retry_opens_once_or_stops_at_the_bound(recovers, monkeypatch, tmp_path, capsys):
    calls, opened, now = [], [], [0.0]

    def run(args, **_):
        calls.append(args)
        now[0] += 20
        if recovers and len(calls) >= 2:
            opened.append("term_retry")
            reply = {"ok": True, "result": {"terminal": {"handle": "term_retry"}}}
        else:
            reply = {"ok": False, "error": {"code": "selector_not_found"}}
        return subprocess.CompletedProcess(args, 0, json.dumps(reply), "")

    monkeypatch.setenv("PLOT_SESSION_STATE_DIR", str(tmp_path))
    for method in ("ready", "register", "name"):
        monkeypatch.setattr(cli.terminal, method, lambda *_: True)
    monkeypatch.setattr(cli.terminal.subprocess, "run", run)
    monkeypatch.setattr(cli.time, "monotonic", lambda: now[0])
    monkeypatch.setattr(cli.time, "sleep", lambda seconds: now.__setitem__(0, now[0] + seconds))
    launch = _worktree(tmp_path)
    _open_and_join(launch)
    said = capsys.readouterr()
    assert len(calls) > 1 and now[0] <= 60
    assert opened == (["term_retry"] if recovers else [])
    assert launch.orca_file.exists() is recovers
    assert ("selector_not_found" in said.err) is (not recovers)
    assert ("polling for the session anyway" in said.err) is (not recovers)
    assert len(said.err.splitlines()) == (0 if recovers else 1)


def test_refusal_then_handleless_reply_reports_the_latest_failure(monkeypatch, tmp_path, capsys):
    replies = iter(
        [
            {"ok": False, "error": {"code": "selector_not_found"}},
            {"ok": True, "result": {"terminal": {}}},
        ]
    )
    calls = []

    def run(args, **_):
        calls.append(args)
        return subprocess.CompletedProcess(args, 0, json.dumps(next(replies)), "")

    monkeypatch.setenv("PLOT_SESSION_STATE_DIR", str(tmp_path))
    monkeypatch.setattr(cli.terminal, "ready", lambda: True)
    monkeypatch.setattr(cli.terminal, "register", lambda _: None)
    monkeypatch.setattr(cli.terminal.subprocess, "run", run)
    monkeypatch.setattr(cli.time, "sleep", lambda _: None)
    launch = _worktree(tmp_path)
    _open_and_join(launch)
    said = capsys.readouterr()
    assert "unreadable_reply" in said.err and "selector_not_found" not in said.err
    assert "polling for the session anyway" in said.err and len(said.err.splitlines()) == 1
    assert len(calls) == 2 and not launch.orca_file.exists()


def test_background_name_thread_joins_even_when_delivery_raises(monkeypatch, tmp_path):
    """The background workspace-naming thread must finish before _launch propagates Stop."""
    import threading

    finished = threading.Event()
    gate = threading.Event()

    def slow_name(*_):
        gate.wait(timeout=2)
        finished.set()
        return True

    monkeypatch.setenv("PLOT_SESSION_STATE_DIR", str(tmp_path))
    monkeypatch.setenv("PLOT_SESSION_NO_LAUNCH", "0")
    launch = _worktree(tmp_path)
    monkeypatch.setattr(cli, "_prepare", lambda *_: None)
    monkeypatch.setattr(cli.report, "prepare_identity", lambda *_: None)
    monkeypatch.setattr(cli.command, "line", lambda *_: "echo ok")
    monkeypatch.setattr(cli.command, "write", lambda *_: None)
    monkeypatch.setattr(cli.native_check, "check", lambda *_: None)
    monkeypatch.setattr(cli.terminal, "ready", lambda: True)
    monkeypatch.setattr(cli.terminal, "create", lambda *_: "term_1")
    monkeypatch.setattr(cli.terminal, "name", slow_name)

    def fail_deliver(*_):
        gate.set()
        raise Stop(1, "delivery failed")

    monkeypatch.setattr(cli.confirm, "deliver", fail_deliver)
    with pytest.raises(Stop, match="delivery failed"):
        cli._launch(launch)
    assert finished.is_set()


def test_parallel_owners_refusal_keeps_precedence_and_skips_claim_and_kickoff(
    monkeypatch, tmp_path
):
    """Owner failure wins over read-only errors and never reaches issue.claim or kickoff.resolve."""
    reached = []
    launch = Launch("example-client", "example-client-a", str(tmp_path), managed_by="bot:Missing")
    monkeypatch.setattr(cli.arguments, "check_model", lambda *_: None)
    monkeypatch.setattr(cli.target, "policy", lambda *_: None)
    monkeypatch.setattr(cli.arguments, "check_tool_arguments", lambda *_: None)
    monkeypatch.setattr(cli.arguments, "check_sources", lambda *_: None)
    monkeypatch.setattr(cli.arguments, "check_proof", lambda *_: None)
    monkeypatch.setattr(cli.tier, "apply", lambda *_: None)
    monkeypatch.setattr(
        cli.target, "owners", lambda *_: (_ for _ in ()).throw(Stop(1, "owners failed"))
    )
    monkeypatch.setattr(cli.target, "declaration", lambda *_: None)
    monkeypatch.setattr(cli.target, "repository", lambda *_: None)
    monkeypatch.setattr(cli.target, "saved_tool", lambda *_: None)
    monkeypatch.setattr(cli.repositories, "preflight", lambda *_: None)
    monkeypatch.setattr(cli.target, "sources", lambda *_: None)
    monkeypatch.setattr(cli, "_admit_tool", lambda *_: None)
    monkeypatch.setattr(cli.issue, "claim", lambda *_: reached.append("claim"))
    monkeypatch.setattr(cli.kickoff, "resolve", lambda *_: reached.append("kickoff"))
    with pytest.raises(Stop, match="owners failed"):
        cli._launch_target(launch, [], "")
    assert reached == []

    monkeypatch.setattr(
        cli.target, "declaration", lambda *_: (_ for _ in ()).throw(Stop(1, "declaration failed"))
    )
    with pytest.raises(Stop, match="owners failed"):
        cli._launch_target(launch, [], "")
    assert reached == []
