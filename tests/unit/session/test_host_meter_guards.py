"""Regression guards for multi-board fail-closed checks and pre-launch TOCTOU races."""

import json
from pathlib import Path
import subprocess

import pytest

from slopmeister.session import (
    context_redispatch,
    host_meter,
    host_meter_board,
    host_meter_notice,
    prompt_record,
)
from slopmeister.session.decision_board import store as board_store
from tests.unit.session.test_host_meter import SESSION, _patch_env, _setup_worker


def _isolate_home(monkeypatch, home: Path) -> None:
    monkeypatch.setenv("HOME", str(home))
    monkeypatch.setenv("XDG_STATE_HOME", str(home / ".local/state"))
    monkeypatch.setattr(host_meter_board.board, "HOST_CONFIG", home / "no-host-board.json")


def test_local_board_without_mode_key_still_blocks_open_question(tmp_path, monkeypatch):
    """Bug: board.json without a mode key bypassed _board_configured and skipped local board."""
    setup = _setup_worker(tmp_path)
    home = setup[0]
    _patch_env(monkeypatch, setup, stub_boards=False)
    _isolate_home(monkeypatch, home)
    cfg = home / ".config/slopmeister/board.json"
    cfg.parent.mkdir(parents=True)
    cfg.write_text(json.dumps({"port": 8447}))
    cfg.chmod(0o600)

    queried = []

    def fake_ask(args, request, name):
        assert vars(args) == dict(config=None, environment=None, run="run_example123", board=None)
        assert request == {"op": "list"}
        queried.append(name)
        return {"questions": [{"number": 7}]}

    monkeypatch.setattr(host_meter_board.board, "_ask", fake_ask)
    assert host_meter.sweep(dry_run=True)["actions"][0]["action"] == "question-not-clear"
    assert queried == ["local"]

    monkeypatch.setattr(host_meter_board.board, "_ask", lambda *_a: {"questions": []})
    assert host_meter.sweep(dry_run=True)["actions"][0]["action"] == "would-redispatch"

    # Malformed board.json fails closed rather than skipping the check.
    cfg.write_text("{not-json")
    assert host_meter.sweep(dry_run=True)["actions"][0]["action"] == "question-not-clear"


def _setup_remote_with_board_dir(tmp_path, monkeypatch):
    setup = _setup_worker(tmp_path)
    home = setup[0]
    _patch_env(monkeypatch, setup, stub_boards=False)
    _isolate_home(monkeypatch, home)
    monkeypatch.setattr(host_meter_board.board, "_remote_settings", lambda args: {"host": "board"})
    board_dir = home / ".local/state/slopmeister/board"
    board_dir.mkdir(parents=True, mode=0o700)
    return board_dir


def test_restored_remote_board_still_checks_running_local_fallback_socket(tmp_path, monkeypatch):
    """Bug: after remote board recovered empty, an unanswered local socket question was missed."""
    board_dir = _setup_remote_with_board_dir(tmp_path, monkeypatch)
    (board_dir / "agent.sock").write_text("")
    seen = []

    def ask_both(_args, _req, name):
        seen.append(name)
        return {"questions": [{"number": 9}]} if name == "local" else {"questions": []}

    monkeypatch.setattr(host_meter_board.board, "_ask", ask_both)
    assert host_meter.sweep(dry_run=True)["actions"][0]["action"] == "question-not-clear"
    assert seen == ["remote", "local"]


def test_restored_remote_board_still_checks_stopped_local_fallback_store(tmp_path, monkeypatch):
    """Bug: after local fallback stopped, an unanswered question in board.sqlite3 was missed."""
    board_dir = _setup_remote_with_board_dir(tmp_path, monkeypatch)
    db_path = board_dir / "board.sqlite3"
    question = {
        "title": "Decision",
        "context": "Need answer",
        "recommendation": "Option A",
        "options": ["Option A", "Option B"],
    }
    number = board_store.post(db_path, ("run_example123", ""), (question, "slopmeister"))
    monkeypatch.setattr(host_meter_board.board, "_ask", lambda *_a: {"questions": []})
    assert host_meter.sweep(dry_run=True)["actions"][0]["action"] == "question-not-clear"

    board_store.withdraw(db_path, "run_example123", number)
    board_store.post(db_path, ("run_another", ""), (question, "slopmeister"))
    assert host_meter.sweep(dry_run=True)["actions"][0]["action"] == "would-redispatch"

    other = db_path.rename(board_dir / "other.sqlite3")
    db_path.symlink_to(other)
    assert host_meter.sweep(dry_run=True)["actions"][0]["action"] == "question-not-clear"


def test_prelaunch_recheck_blocks_late_window_or_board_question(tmp_path, monkeypatch):
    """Bug: a Window open: marker or board question arriving before launch was not re-checked."""
    setup = _setup_worker(tmp_path)
    _home, _source_root, _repo, workspace, _meter, status = setup
    _patch_env(monkeypatch, setup)
    notes = workspace / "example-worker-NOTES.md"
    launched = []
    monkeypatch.setattr(host_meter.subprocess, "run", lambda argv, **kw: launched.append(argv))

    calls = [0]

    def status_adds_window(_host):
        calls[0] += 1
        if calls[0] == 2:
            notes.write_text(notes.read_text() + "Window open: deploy\n")
        return status

    monkeypatch.setattr(context_redispatch, "_status", status_adds_window)
    out = host_meter.sweep(dry_run=False)
    assert out["actions"][0]["action"] == "state-changed" and launched == []

    # Remove window blocker; simulate a board question opening before the second status check.
    notes.write_text(notes.read_text().replace("Window open: deploy\n", ""))
    board_reads = [0]

    def board_opens_late(_sr, _task):
        board_reads[0] += 1
        return board_reads[0] == 1

    monkeypatch.setattr(context_redispatch, "_status", lambda _host: status)
    monkeypatch.setattr(host_meter, "_board_clear", board_opens_late)
    out2 = host_meter.sweep(dry_run=False)
    assert out2["actions"][0]["action"] == "state-changed" and launched == []


def _set_manager(workspace: Path, manager_run: object) -> None:
    state_file = workspace / ".slopmeister-config/state.json"
    saved = json.loads(state_file.read_text())
    saved["manager_run"] = manager_run
    state_file.write_text(json.dumps(saved))


def _orca_reply(ok: bool) -> bytes:
    if ok:
        return json.dumps({"ok": True, "result": {"messageId": "msg_1"}}).encode()
    return json.dumps({"ok": False, "error": {"message": "offline"}}).encode()


def _stub_failure_run(sends: list[tuple[list[str], str]], stderr: str):
    def fake_run(argv, **kwargs):
        if argv[0] == "/fake/orca":
            sends.append((argv[1:], kwargs["input"].decode("utf-8")))
            return subprocess.CompletedProcess(argv, 0, _orca_reply(True), b"")
        return subprocess.CompletedProcess(argv, 1, "PRIVATE_STDOUT_SECRET\n", stderr)

    return fake_run


def test_failed_redispatch_logs_only_last_stderr_line_and_mails_manager_once(
    tmp_path, monkeypatch, capsys
):
    """Bug: failed restart dropped launcher stderr and never alerted the worker's manager."""
    setup = _setup_worker(tmp_path)
    workspace = setup[3]
    _set_manager(workspace, "bot:Lead")
    _patch_env(monkeypatch, setup)
    monkeypatch.setattr(prompt_record, "orca", lambda: "/fake/orca")
    expected = "Error: cannot check for a live codex worker: inspection command unavailable: lsof"
    sends: list[tuple[list[str], str]] = []
    stderr = f"PRIVATE_EARLIER_STDERR\n\x1b[0;31m{expected}\x1b[0m\n"
    monkeypatch.setattr(host_meter.subprocess, "run", _stub_failure_run(sends, stderr))

    assert host_meter.main(["run"]) == 1
    captured = capsys.readouterr()
    row = json.loads(captured.out)["actions"][0]
    assert (row["action"], row["error"], row["manager_notified"]) == (
        "redispatch-failed",
        expected,
        True,
    )
    assert f"host-meter: redispatch-failed for example-worker: {expected}" in captured.err
    leaked = ("PRIVATE_STDOUT_SECRET", "PRIVATE_EARLIER_STDERR", "Original kickoff", "\x1b")
    assert all(token not in captured.out + captured.err for token in leaked)

    assert len(sends) == 1 and sends[0][0] == [
        "orchestration",
        "send",
        "--to",
        "bot:Lead",
        "--type",
        "status",
        "--subject",
        "Redispatch failed: example-worker",
        "--body-file",
        "-",
        "--json",
        "--full",
    ]
    expected_body = (
        "Automatic context redispatch failed on this host and will not retry.\n"
        f"Task: example-worker\nWorkspace: {workspace}\nTool: codex\nSession: {SESSION}\n"
        f"Error: {expected}\n"
        "This notice is information and grants nothing.\n"
    )
    assert sends[0][1] == expected_body

    assert host_meter.main(["run"]) == 0
    assert json.loads(capsys.readouterr().out)["actions"][0]["reason"] == "already-handled"
    assert len(sends) == 1


def test_failed_redispatch_routes_paired_manager_and_truncates_error(tmp_path, monkeypatch, capsys):
    """Paired manager gets --on <env>, and long/control-char stderr is sanitized and capped."""
    setup = _setup_worker(tmp_path)
    workspace = setup[3]
    _set_manager(workspace, "laptop:bot:Lead")
    _patch_env(monkeypatch, setup)
    monkeypatch.setattr(prompt_record, "orca", lambda: "/fake/orca")
    long_line = "Error:\t\x07" + "x" * 300
    sends: list[list[str]] = []

    def fake_run(argv, **_kw):
        if argv[0] == "/fake/orca":
            sends.append(argv[1:])
            return subprocess.CompletedProcess(argv, 0, _orca_reply(True), b"")
        return subprocess.CompletedProcess(argv, 1, "secret stdout", f"old\n{long_line}\n")

    monkeypatch.setattr(host_meter.subprocess, "run", fake_run)
    assert host_meter.main(["run"]) == 1
    captured = capsys.readouterr()
    row = json.loads(captured.out)["actions"][0]
    assert len(row["error"]) == host_meter_notice.ERROR_LIMIT
    assert row["error"].startswith("Error: xxx") and "\x07" not in row["error"]
    assert row["manager_notified"] is True
    assert len(sends) == 1 and sends[0][:6] == [
        "orchestration",
        "send",
        "--on",
        "laptop",
        "--to",
        "bot:Lead",
    ]


def test_failed_redispatch_reports_notify_failure_and_timeout(tmp_path, monkeypatch, capsys):
    """Notice failure, empty stderr, and launcher timeout all fail loudly without crashing."""
    assert host_meter_notice.last_error_line("  \x1b[0;31m\x1b[0m \n", 2, "") == "launcher exited 2"
    assert host_meter_notice.last_error_line("", 0, "") == "launcher did not report delivery"

    setup = _setup_worker(tmp_path)
    _set_manager(setup[3], "bot:Lead")
    _patch_env(monkeypatch, setup)
    monkeypatch.setattr(prompt_record, "orca", lambda: "/fake/orca")

    def fake_run(argv, **_kw):
        if argv[0] == "/fake/orca":
            return subprocess.CompletedProcess(argv, 1, _orca_reply(False), b"")
        raise subprocess.TimeoutExpired(argv, 180)

    monkeypatch.setattr(host_meter.subprocess, "run", fake_run)
    assert host_meter.main(["run"]) == 1
    captured = capsys.readouterr()
    row = json.loads(captured.out)["actions"][0]
    assert (row["action"], row["error"], row["manager_notified"]) == (
        "redispatch-failed",
        "launcher timed out",
        False,
    )
    assert "host-meter: redispatch-failed for example-worker: launcher timed out" in captured.err
    assert "host-meter: manager notice failed for example-worker: offline" in captured.err


def test_failed_redispatch_handles_missing_orca_and_oserror(tmp_path, monkeypatch, capsys):
    """Missing Orca binary and OSError on launcher start degrade cleanly without crashing."""
    setup = _setup_worker(tmp_path)
    _set_manager(setup[3], "bot:Lead")
    _patch_env(monkeypatch, setup)
    monkeypatch.setattr(prompt_record, "orca", lambda: None)
    monkeypatch.setattr(
        host_meter.subprocess,
        "run",
        lambda *_a, **_kw: (_ for _ in ()).throw(FileNotFoundError("no binary")),
    )
    assert host_meter.main(["run"]) == 1
    captured = capsys.readouterr()
    row = json.loads(captured.out)["actions"][0]
    assert row["error"] == "launcher failed to start: FileNotFoundError"
    assert row["manager_notified"] is False
    assert "Orca CLI unavailable" in captured.err


@pytest.mark.parametrize("bad_manager", [None, "", 123, "local:bot:Lead", "run:run_1", "--body"])
def test_invalid_or_missing_manager_route_skips_mail_without_breaking_failure_log(
    tmp_path, monkeypatch, capsys, bad_manager
):
    """Invalid or non-bot manager_run never blocks failure logging or runs Orca send."""
    setup = _setup_worker(tmp_path)
    workspace = setup[3]
    _set_manager(workspace, bad_manager)
    _patch_env(monkeypatch, setup)
    sends: list[list[str]] = []
    monkeypatch.setattr(prompt_record, "orca", lambda: "/fake/orca")
    monkeypatch.setattr(host_meter.subprocess, "run", lambda argv, **_kw: sends.append(argv))
    monkeypatch.setattr(host_meter, "_repo_root", lambda _ws: None)
    assert host_meter.main(["run"]) == 1
    captured = capsys.readouterr()
    row = json.loads(captured.out)["actions"][0]
    assert row["action"] == "repository-unreadable"
    assert row["error"] == "repository root unreadable"
    assert "manager_notified" not in row
    assert sends == []


def test_successful_redispatch_writes_no_error_or_manager_mail_and_checks_kwargs(
    tmp_path, monkeypatch, capsys
):
    """A delivered restart stays silent on stderr, sends no alert, and passes safe run kwargs."""
    setup = _setup_worker(tmp_path)
    _home, source_root, _repo, workspace, _meter, _status = setup
    _set_manager(workspace, "bot:Lead")
    _patch_env(monkeypatch, setup)
    seen: list[tuple[list[str], dict]] = []

    def fake_run(argv, **kwargs):
        seen.append((argv, kwargs))
        return subprocess.CompletedProcess(argv, 0, "plot-session: delivered\n", "")

    monkeypatch.setattr(host_meter.subprocess, "run", fake_run)
    assert host_meter.main(["run"]) == 0
    captured = capsys.readouterr()
    row = json.loads(captured.out)["actions"][0]
    assert row["action"] == "redispatched"
    assert "error" not in row and "manager_notified" not in row and captured.err == ""
    assert len(seen) == 1
    kw = seen[0][1]
    expected_kw = {
        "text": True,
        "encoding": "utf-8",
        "errors": "replace",
        "cwd": str(source_root),
        "capture_output": True,
        "timeout": host_meter.LAUNCH_TIMEOUT,
        "check": False,
    }
    assert {k: kw[k] for k in expected_kw} == expected_kw


@pytest.mark.parametrize(
    "case",
    [
        (0, "plot-session: not delivered\n", "launcher did not report delivery"),
        (2, "plot-session: delivered\n", "launcher exited 2"),
    ],
)
def test_non_delivery_or_nonzero_exit_with_empty_stderr_reports_fallback_error(
    tmp_path, monkeypatch, capsys, case
):
    """Exit 0 without delivery or nonzero exit with empty stderr both fail with a clear reason."""
    code, stdout, expected = case
    setup = _setup_worker(tmp_path)
    _patch_env(monkeypatch, setup)
    monkeypatch.setattr(
        host_meter.subprocess,
        "run",
        lambda argv, **_kw: subprocess.CompletedProcess(argv, code, stdout, ""),
    )
    assert host_meter.main(["run"]) == 1
    captured = capsys.readouterr()
    row = json.loads(captured.out)["actions"][0]
    assert row["action"] == "redispatch-failed" and row["error"] == expected
    assert expected in captured.err


def test_last_error_line_drops_ansi_tail_kickoff_echo_and_pause_reason():
    """ANSI-only tail, kickoff echo, and pause reasons never leak private text."""
    last = host_meter_notice.last_error_line
    assert last("PRIVATE\n\x1b[0m\n", 1, "") == "launcher exited 1"
    assert last("PRIVATE\n\x1b]0;title\x07\n", 1, "") == "launcher exited 1"
    assert last("Error: lsof missing\n\n", 1, "") == "Error: lsof missing"
    kickoff = "Mode: freeform\n\nSole recovery owner: host:local\n"
    assert last("Sole recovery owner: host:local\n", 1, kickoff) == "launcher exited 1"
    paused = (
        "Error: codex is paused until 2099-01-01T00:00:00+00:00, "
        'reason "say \\"secret\\"", see ~/.config/slopmeister/models.toml\n'
    )
    redacted = (
        "Error: codex is paused until 2099-01-01T00:00:00+00:00, "
        "reason [redacted], see ~/.config/slopmeister/models.toml"
    )
    assert last(paused, 1, kickoff) == redacted
