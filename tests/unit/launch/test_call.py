"""Launch failures preserve possible workers and do not start after refused preflight."""

import pytest

from slopmeister.launch import cli, model
from slopmeister.launch.model import Launch, Stop


def test_polling_can_pause_without_starting_a_child():
    assert model.pause(0) is None


def test_unexpected_failure_after_open_reports_that_a_worker_may_be_live(monkeypatch, capsys):
    """Bug: an exception after opening rolled back resources beneath a possible worker."""
    launch = Launch("scratch", "scratch-one", "/repo")

    def fail(current, prepared):
        current.open_attempted = True
        raise RuntimeError("after open")

    monkeypatch.setattr(cli, "_validate", lambda argv, worktree_file: launch)
    monkeypatch.setattr(cli, "_launch", fail)
    assert cli.run([]) == (1, True)
    assert "RuntimeError: after open" in capsys.readouterr().err
    launch.open_attempted = False
    monkeypatch.setattr(
        cli, "_launch", lambda current, prepared: (_ for _ in ()).throw(RuntimeError("before open"))
    )
    with pytest.raises(RuntimeError, match="before open"):
        cli.run([])


def test_failed_write_tool_preflight_opens_no_terminal(monkeypatch, tmp_path, capsys):
    """Bug: a worker opens without the write tools it relies on and loses them silently."""
    launch = Launch("scratch", "scratch-one", "/repo")
    monkeypatch.delenv("PLOT_SESSION_NO_LAUNCH", raising=False)
    monkeypatch.setenv("PLOT_SESSION_STATE_DIR", str(tmp_path))
    monkeypatch.setattr(cli, "_validate", lambda argv, worktree_file: launch)
    monkeypatch.setattr(cli, "_prepare", lambda current: None)
    monkeypatch.setattr(cli.report, "prepare_identity", lambda current: None)
    monkeypatch.setattr(cli.command, "line", lambda current: "cd /w && tool")
    monkeypatch.setattr(cli.command, "write", lambda current: None)
    stop = Stop(1, "native write tools jira_write cannot start")
    monkeypatch.setattr(cli.native_check, "check", lambda current: (_ for _ in ()).throw(stop))
    monkeypatch.setattr(cli, "_open", lambda current: pytest.fail("the terminal opened"))
    assert cli.run([]) == (1, False)
    assert "native write tools jira_write cannot start" in capsys.readouterr().err
