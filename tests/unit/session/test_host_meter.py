"""Per-host metering enforces sole ownership, fail-closed checks, and single-attempt redispatch."""

import fcntl
import json
from pathlib import Path
import subprocess

import pytest

from slopmeister.session import context_redispatch, host_meter, host_meter_board, launch_identity

SESSION = "00000000-0000-4000-8000-000000000001"
REQUEST = f"Context redispatch request: {SESSION}"


def _setup_worker(tmp_path: Path, *, tool: str = "codex", proof_owner: object = None):
    home = tmp_path / "home"
    home.mkdir()
    source_root = tmp_path / "slopmeister"
    (source_root / "bin").mkdir(parents=True)
    slop_bin = source_root / "bin/slopmeister"
    slop_bin.write_text("#!/bin/sh\nexit 0\n")
    slop_bin.chmod(0o755)
    tmp_ps = source_root / "tmp/plot-session"
    tmp_ps.mkdir(parents=True)
    (tmp_ps / "example-worker.md").write_text("Mode: spine\n\nOriginal kickoff.\n")
    (tmp_ps / "example-worker.run").write_text("run_example123\n")
    repo = tmp_path / "repo"
    workspace = repo / ".worktrees/example-worker"
    workspace.mkdir(parents=True)
    (workspace / ".slopmeister-config").mkdir()
    state = {
        "plot": "slopmeister",
        "directory": False,
        "source_root": str(source_root),
        "proof_owner": proof_owner,
    }
    state_file = workspace / ".slopmeister-config/state.json"
    state_file.write_text(json.dumps(state))
    state_file.chmod(0o600)
    notes = workspace / "example-worker-NOTES.md"
    notes.write_text(f"# Task\n\n{REQUEST}\nContext recovery owner: host:local\n")
    meter = {
        "schema": 1,
        "available": True,
        "complete": True,
        "live": True,
        "malformed": 0,
        "sessions": [
            {
                "client": tool,
                "sessionId": SESSION,
                "workspace": workspace.name,
                "model": "example-model",
                "context": {"current": 100, "peak": 300, "window": 1000},
                "compactions": {"count": 3},
            }
        ],
    }
    status = {
        "ok": True,
        "result": {
            "truncated": False,
            "worktrees": [
                {
                    "path": str(workspace),
                    "agents": [
                        {
                            "agentType": tool,
                            "state": "done",
                            "agentWait": None,
                            "hasLivePty": True,
                            "orcaSessionId": "worker-1",
                            "updatedAt": 2000,
                        }
                    ],
                }
            ],
        },
    }
    return home, source_root, repo, workspace, meter, status


def _patch_env(monkeypatch, setup: tuple, *, stub_boards: bool = True):
    home, _source_root, repo, workspace, meter, status = setup
    monkeypatch.setattr(launch_identity, "state_home", lambda: home / ".local/state")
    launch_identity.write(workspace, ("example-worker", "codex", SESSION))
    monkeypatch.setattr(context_redispatch, "_status", lambda host: status)
    monkeypatch.setattr(host_meter.context_meter, "read", lambda host: meter)
    if stub_boards:
        monkeypatch.setattr(host_meter_board, "active_boards", lambda: ([], None))
    monkeypatch.setattr(host_meter, "_repo_root", lambda ws: repo)


def test_host_meter_keeps_the_model_change_of_a_redispatch(tmp_path, monkeypatch):
    """Bug: a worker moved to another model and the meter result did not say so."""
    _patch_env(monkeypatch, _setup_worker(tmp_path))
    changed = 'plot-session: model changed from "old" to "new", reason (from the map)'
    output = f"plot-session: other\n{changed}\nplot-session: delivered\n"
    monkeypatch.setattr(
        host_meter.subprocess,
        "run",
        lambda argv, **_kw: subprocess.CompletedProcess(argv, 0, output, ""),
    )
    action = host_meter.sweep(dry_run=False)["actions"][0]["action"]
    assert action == f"redispatched, {changed}"


def test_host_meter_redispatches_verified_worker_once_and_records_handled(tmp_path, monkeypatch):
    """Verified host:local worker is redispatched once locally, and a second pass skips it."""
    setup = _setup_worker(tmp_path)
    _home, source_root, repo, workspace, _meter, _status = setup
    _patch_env(monkeypatch, setup)
    launched = []

    def fake_run(argv, **kwargs):
        launched.append((argv, kwargs["input"]))
        return subprocess.CompletedProcess(argv, 0, "plot-session: delivered\n", "")

    monkeypatch.setattr(host_meter.subprocess, "run", fake_run)
    dry = host_meter.sweep(dry_run=True)
    assert dry["actions"] == [
        {
            "workspace": str(workspace),
            "task": "example-worker",
            "tool": "codex",
            "session_id": SESSION,
            "action": "would-redispatch",
        }
    ]
    assert launched == []

    first = host_meter.sweep(dry_run=False)
    assert first["actions"][0]["action"] == "redispatched"
    assert len(launched) == 1
    assert launched[0][0] == [
        str(source_root / "bin/slopmeister"),
        "plot-session",
        str(repo),
        "slopmeister",
        "example-worker",
        "--redispatch",
        "--tool",
        "codex",
    ]
    assert launched[0][1].startswith("Mode: spine\n\n")
    assert "Dispatcher: bot:Dispatcher\n" in launched[0][1]
    assert "Sole recovery owner: host:local\n" in launched[0][1]

    second = host_meter.sweep(dry_run=False)
    assert [row["reason"] for row in second["actions"]] == ["already-handled"]
    assert len(launched) == 1


HOST = "Context recovery owner: host:local"
# Puts the end of HOST at the last byte of the 8 KB that the checks read.
FILL = "x" * (8192 - len(f"# Task\n\n{REQUEST}\n\n{HOST}"))


@pytest.mark.parametrize(
    ("lines", "reason"),
    [
        ([REQUEST, HOST], None),
        ([f"- {REQUEST}", f"* {HOST}"], None),
        ([f"- - {REQUEST}", HOST], "silent"),
        ([HOST], "silent"),
        ([f"{REQUEST} at 12:00", HOST], "bad-request-line"),
        ([REQUEST, f"- {REQUEST} at 12:00", HOST], "bad-request-line"),
        ([f"{REQUEST} at 12:00", REQUEST, HOST], "bad-request-line"),
        ([REQUEST, f"- {HOST}, the Linux timer"], "bad-owner-line"),
        ([REQUEST, "Context recovery owner: bot:Lead", HOST], "bad-owner-line"),
        ([REQUEST], "bad-owner-line"),
        ([REQUEST, "Context recovery owner: host:localhost-bot"], "other-owner"),
        ([REQUEST, "Context recovery owner: bot:Lead"], "other-owner"),
        ([REQUEST, HOST, "Board question open: 1"], "open-question-or-window"),
        # Both read the first 8 KB, also when a character is cut in two there.
        ([REQUEST, HOST, "x" + "ü" * 5000], None),
        (["x" * 8192, REQUEST, HOST], "silent"),
        ([REQUEST, FILL, HOST], None),
        # A longer owner cut there reads as this host.
        ([REQUEST, FILL, f"{HOST}host-bot"], "bad-owner-line"),
    ],
)
def test_the_timer_and_the_worker_check_read_the_same_request(tmp_path, monkeypatch, lines, reason):
    """Bug: a worker wrote both lines as list items with a remark. Its own check called the request
    sent, and the timer skipped it on every run without a word, so the worker waited for good."""
    setup = _setup_worker(tmp_path)
    workspace = setup[3]
    _patch_env(monkeypatch, setup)
    (workspace / "example-worker-NOTES.md").write_text("# Task\n\n" + "\n".join(lines) + "\n")
    actions = host_meter.sweep(dry_run=True)["actions"]
    found = [(row["action"], row.get("reason")) for row in actions]
    expected = {None: [("would-redispatch", None)], "silent": []}
    assert found == expected.get(reason, [("skipped", reason)])

    # A test run inside a Codex session has that session's own identity.
    monkeypatch.delenv("CODEX_THREAD_ID", raising=False)
    own = context_redispatch.inspect(workspace, questions_clear=True, windows_clear=True)
    if reason in ("bad-request-line", "bad-owner-line"):
        assert (own["action"], own["reason"]) == ("fix-notes", reason)
        # The worker corrects the line it is shown, so that line must name the fault.
        assert own["line"] in (
            f"{REQUEST} at 12:00",
            f"{HOST}, the Linux timer",
            "Context recovery owner: bot:Lead, host:local",
            "Context recovery owner: missing",
        )
        # A corrected line sends the request, so an open question or window holds the repair too.
        for clear in ((True, False), (False, True)):
            held = context_redispatch.inspect(
                workspace, questions_clear=clear[0], windows_clear=clear[1]
            )
            assert held["action"] == "protected" and "line" not in held
    else:
        assert own["action"] == ("request" if reason == "silent" else "already-requested")


def test_the_notes_head_keeps_a_whole_last_line_and_any_bytes(tmp_path):
    """Bug: a line cut at the limit could name another owner, and notes are not always UTF-8."""
    notes = tmp_path / "worker-NOTES.md"
    notes.write_bytes(b"a\n" + b"\xff" * 8190)
    assert host_meter.worker_status_activity.notes_head(notes) == "a\n" + "\ufffd" * 8190
    notes.write_bytes(b"a\n" + b"\xff" * 8191)
    assert host_meter.worker_status_activity.notes_head(notes) == "a\n"


def test_host_meter_rejects_unowned_or_symlinked_notes(tmp_path, monkeypatch):
    """Bug: notes owned by another user or symlinked could inject a redispatch marker."""
    setup = _setup_worker(tmp_path)
    workspace = setup[3]
    _patch_env(monkeypatch, setup)
    notes = workspace / "example-worker-NOTES.md"
    seen_owned: list[bool] = []
    real_regular = launch_identity.regular_file

    def deny_owned(info, *, owned: bool = False):
        seen_owned.append(owned)
        return False if owned else real_regular(info, owned=False)

    monkeypatch.setattr(launch_identity, "regular_file", deny_owned)
    assert host_meter.worker_status_activity.notes_head(notes) is None
    assert seen_owned == [True]

    monkeypatch.setattr(launch_identity, "regular_file", real_regular)
    target = tmp_path / "outside.md"
    target.write_text(notes.read_text())
    notes.unlink()
    notes.symlink_to(target)
    assert host_meter.sweep(dry_run=True)["actions"] == []


def test_host_meter_skips_proof_sessions_and_refuses_open_board_question(tmp_path, monkeypatch):
    """Proof sessions are never redispatched, and an open decision-board question blocks restart."""
    setup = _setup_worker(tmp_path, proof_owner="owner-1")
    workspace = setup[3]
    _patch_env(monkeypatch, setup)
    (refused,) = host_meter.sweep(dry_run=True)["actions"]
    assert (refused["action"], refused["reason"]) == ("skipped", "session-state")

    state_file = workspace / ".slopmeister-config/state.json"
    saved = json.loads(state_file.read_text())
    saved["proof_owner"] = None
    state_file.write_text(json.dumps(saved))
    monkeypatch.setattr(host_meter_board, "active_boards", lambda: (["remote"], None))
    monkeypatch.setattr(
        host_meter_board.board, "_ask", lambda _a, _r, _m: {"questions": [{"number": 42}]}
    )
    out = host_meter.sweep(dry_run=True)
    assert out["actions"][0]["action"] == "question-not-clear"


def test_host_meter_exits_locked_when_another_run_holds_lock(tmp_path, monkeypatch):
    setup = _setup_worker(tmp_path)
    home = setup[0]
    _patch_env(monkeypatch, setup)
    lock_path = home / ".local/state/slopmeister" / host_meter.LOCK_FILE
    lock_path.parent.mkdir(parents=True, exist_ok=True)
    lock_path.write_bytes(b"")
    lock_path.chmod(0o600)
    with lock_path.open("rb+") as held:
        fcntl.flock(held.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
        assert host_meter.sweep(dry_run=True) == {"status": "locked", "checked": 0, "actions": []}


def test_launch_state_dir_resolves_main_checkout_from_linked_worktree(tmp_path, monkeypatch):
    """Bug: a worker launched from a linked worktree wrote tmp/plot-session on main, not in the
    worktree, so host_meter returned unknown-mode until it resolved main_checkout."""
    main_repo = tmp_path / "slopmeister"
    worktree = main_repo / ".worktrees/wt"
    worktree.mkdir(parents=True)
    (worktree / ".git").write_text("gitdir: ../../.git/worktrees/wt\n")
    monkeypatch.delenv("PLOT_SESSION_STATE_DIR", raising=False)
    monkeypatch.setattr(host_meter, "_repo_root", lambda _p: main_repo)
    assert host_meter._launch_state_dir(worktree) == main_repo / "tmp/plot-session"
    monkeypatch.setenv("PLOT_SESSION_STATE_DIR", str(tmp_path / "override"))
    assert host_meter._launch_state_dir(worktree) == tmp_path / "override"


def test_host_meter_handles_directory_sessions_and_prelaunch_stale_recheck(tmp_path, monkeypatch):
    """Directory sessions pass --directory, and a state change before launch aborts cleanly."""
    setup = _setup_worker(tmp_path)
    _home, source_root, _repo, workspace, _meter, status = setup
    _patch_env(monkeypatch, setup)
    state_file = workspace / ".slopmeister-config/state.json"
    saved = json.loads(state_file.read_text())
    saved["directory"] = True
    state_file.write_text(json.dumps(saved))

    # Pre-launch recheck sees worker went back to working -> refuses without launching or recording.
    working = json.loads(json.dumps(status))
    working["result"]["worktrees"][0]["agents"][0]["state"] = "working"
    reads = iter([status, working])
    monkeypatch.setattr(context_redispatch, "_status", lambda _host: next(reads))
    launched = []
    monkeypatch.setattr(
        host_meter.subprocess,
        "run",
        lambda argv, **kw: (
            launched.append(argv)
            or subprocess.CompletedProcess(argv, 0, "plot-session: delivered\n", "")
        ),
    )
    aborted = host_meter.sweep(dry_run=False)
    assert aborted["actions"][0]["action"] == "state-changed" and launched == []

    # When fresh status stays done, directory redispatch runs with --directory.
    monkeypatch.setattr(context_redispatch, "_status", lambda _host: status)
    done = host_meter.sweep(dry_run=False)
    assert done["actions"][0]["action"] == "redispatched"
    assert launched == [
        [
            str(source_root / "bin/slopmeister"),
            "plot-session",
            "slopmeister",
            "example-worker",
            "--directory",
            "--redispatch",
            "--tool",
            "codex",
        ]
    ]


def test_host_meter_fails_closed_on_board_errors_and_allows_empty_board(tmp_path, monkeypatch):
    setup = _setup_worker(tmp_path)
    source_root = setup[1]
    _patch_env(monkeypatch, setup)
    monkeypatch.setattr(host_meter_board, "active_boards", lambda: (["remote"], None))
    monkeypatch.setattr(
        host_meter_board.board, "_ask", lambda *_a: (_ for _ in ()).throw(RuntimeError("down"))
    )
    assert host_meter.sweep(dry_run=True)["actions"][0]["action"] == "question-not-clear"

    monkeypatch.setattr(host_meter_board.board, "_ask", lambda *_a: {"questions": "malformed"})
    assert host_meter.sweep(dry_run=True)["actions"][0]["action"] == "question-not-clear"

    monkeypatch.setattr(host_meter_board.board, "_ask", lambda *_a: {"questions": []})
    assert host_meter.sweep(dry_run=True)["actions"][0]["action"] == "would-redispatch"

    # A missing .run file fails closed when a decision board is configured.
    (source_root / "tmp/plot-session/example-worker.run").unlink()
    assert host_meter.sweep(dry_run=True)["actions"][0]["action"] == "question-not-clear"


def test_host_meter_main_exits_nonzero_on_failed_redispatch_without_retrying(
    tmp_path, monkeypatch, capsys
):
    """Bug: failed redispatch returned exit 0 so systemd and doctor never noticed the stall."""
    setup = _setup_worker(tmp_path)
    _patch_env(monkeypatch, setup)
    calls = []
    monkeypatch.setattr(
        host_meter.subprocess,
        "run",
        lambda argv, **kw: calls.append(argv) or subprocess.CompletedProcess(argv, 1, "", "boom"),
    )
    assert host_meter.main(["run"]) == 1
    first = json.loads(capsys.readouterr().out)
    assert first["actions"][0]["action"] == "redispatch-failed"
    assert host_meter.main(["run"]) == 0
    second = json.loads(capsys.readouterr().out)
    assert second["actions"][0]["reason"] == "already-handled" and len(calls) == 1


def test_host_meter_main_exits_nonzero_on_unknown_mode(tmp_path, monkeypatch, capsys):
    """Bug: unknown-mode refusal exited 0 so doctor showed nothing and the worker waited forever."""
    setup = _setup_worker(tmp_path)
    source_root = setup[1]
    _patch_env(monkeypatch, setup)
    (source_root / "tmp/plot-session/example-worker.md").write_text("Kickoff without mode line.\n")
    launched = []
    monkeypatch.setattr(host_meter.subprocess, "run", lambda argv, **kw: launched.append(argv))
    assert host_meter.main(["run"]) == 1
    out = json.loads(capsys.readouterr().out)
    assert out["actions"][0]["action"] == "unknown-mode" and launched == []
