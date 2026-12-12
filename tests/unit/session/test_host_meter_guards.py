"""Regression guards for multi-board fail-closed checks and pre-launch TOCTOU races."""

import json
from pathlib import Path

from slopmeister.session import context_redispatch, host_meter, host_meter_board
from slopmeister.session.decision_board import store as board_store
from tests.unit.session.test_host_meter import _patch_env, _setup_worker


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
