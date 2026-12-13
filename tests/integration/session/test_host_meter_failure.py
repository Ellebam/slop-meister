"""End-to-end host-meter failure logging and manager mail with fake launcher and Orca binaries."""

import json
from pathlib import Path
import shlex
import sys

from slopmeister.session import context_redispatch, host_meter, host_meter_board, launch_identity
from tests.support.fakes import fake_binary

SESSION = "00000000-0000-4000-8000-000000000011"
EXPECTED_ERROR = "Error: cannot check for a live codex worker: inspection command unavailable: lsof"


def _setup_environment(
    tmp_path: Path, monkeypatch, launcher_body: str | None = None
) -> tuple[Path, Path]:
    home = tmp_path / "home"
    home.mkdir()
    source_root = tmp_path / "slopmeister"
    (source_root / "tmp/plot-session").mkdir(parents=True)
    (source_root / "tmp/plot-session/example-worker.md").write_text("Mode: freeform\n\nKickoff.\n")
    default_body = (
        "printf 'PRIVATE_STDOUT\\n'\n"
        "printf 'PRIVATE_PREVIOUS_ERR\\n' >&2\n"
        f"printf '\\033[0;31m{EXPECTED_ERROR}\\033[0m\\n' >&2\n"
        "exit 1\n"
    )
    fake_binary(source_root / "bin", "slopmeister", launcher_body or default_body)
    orca_log = tmp_path / "orca-sends.jsonl"
    orca_script = (
        "import json, sys\n"
        f"open({str(orca_log)!r}, 'a').write("
        "json.dumps({'argv': sys.argv[1:], 'stdin': sys.stdin.read()}) + '\\n')\n"
        "print(json.dumps({'ok': True, 'result': {'messageId': 'msg_example'}}))\n"
    )
    fake_orca = fake_binary(
        tmp_path / "bin",
        "orca",
        f'exec {shlex.quote(sys.executable)} -c {shlex.quote(orca_script)} "$@"',
    )
    repo = tmp_path / "repo"
    workspace = repo / ".worktrees/example-worker"
    (workspace / ".slopmeister-config").mkdir(parents=True)
    state_file = workspace / ".slopmeister-config/state.json"
    state = {
        "plot": "slopmeister",
        "directory": False,
        "source_root": str(source_root),
        "proof_owner": None,
        "manager_run": "bot:Lead",
    }
    state_file.write_text(json.dumps(state))
    state_file.chmod(0o600)
    (workspace / "example-worker-NOTES.md").write_text(
        f"# Task\n\nContext redispatch request: {SESSION}\nContext recovery owner: host:local\n"
    )
    _patch_observations(home, repo, workspace, fake_orca, monkeypatch)
    return workspace, orca_log


def _patch_observations(
    home: Path, repo: Path, workspace: Path, fake_orca: Path, monkeypatch
) -> None:
    meter = {
        "schema": 1,
        "available": True,
        "complete": True,
        "live": True,
        "malformed": 0,
        "sessions": [
            {
                "client": "codex",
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
                            "agentType": "codex",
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
    monkeypatch.setenv("HOME", str(home))
    monkeypatch.setenv("PLOT_SESSION_ORCA", str(fake_orca))
    monkeypatch.setattr(launch_identity, "state_home", lambda: home / ".local/state")
    launch_identity.write(workspace, ("example-worker", "codex", SESSION))
    monkeypatch.setattr(context_redispatch, "_status", lambda _host: status)
    monkeypatch.setattr(host_meter.context_meter, "read", lambda _host: meter)
    monkeypatch.setattr(host_meter_board, "active_boards", lambda: ([], None))
    monkeypatch.setattr(host_meter, "_repo_root", lambda _ws: repo)


def test_host_meter_subprocess_failure_logs_last_line_and_mails_manager_once(
    tmp_path: Path, monkeypatch, capsys
):
    """Real fake launcher and Orca binaries prove end-to-end logging and one-shot manager mail."""
    workspace, orca_log = _setup_environment(tmp_path, monkeypatch)

    assert host_meter.main(["run"]) == 1
    captured = capsys.readouterr()
    row = json.loads(captured.out)["actions"][0]
    assert row["action"] == "redispatch-failed"
    assert row["error"] == EXPECTED_ERROR and row["manager_notified"] is True
    assert f"host-meter: redispatch-failed for example-worker: {EXPECTED_ERROR}" in captured.err
    assert "PRIVATE_STDOUT" not in captured.out + captured.err
    assert "PRIVATE_PREVIOUS_ERR" not in captured.out + captured.err

    sent = [json.loads(line) for line in orca_log.read_text().splitlines()]
    assert len(sent) == 1
    assert sent[0]["argv"][:6] == ["orchestration", "send", "--to", "bot:Lead", "--type", "status"]
    assert f"Workspace: {workspace}\n" in sent[0]["stdin"]
    assert f"Error: {EXPECTED_ERROR}\n" in sent[0]["stdin"]

    # Second run skips already-handled without calling launcher or Orca again.
    assert host_meter.main(["run"]) == 0
    assert json.loads(capsys.readouterr().out)["actions"][0]["reason"] == "already-handled"
    assert len(orca_log.read_text().splitlines()) == 1


def test_host_meter_subprocess_handles_invalid_utf8_ansi_tail_kickoff_echo_and_pause_reason(
    tmp_path: Path, monkeypatch, capsys
):
    """Invalid UTF-8, ANSI tail, kickoff echo, and pause reasons never lose or leak alerts."""
    cases = [
        (
            "bad-utf8",
            "printf '\\377invalid\\nError: lsof missing\\n' >&2\nexit 1\n",
            "Error: lsof missing",
            "invalid",
        ),
        (
            "ansi-tail",
            "printf 'PRIVATE_PREVIOUS_ERR\\n\\033[0m\\n' >&2\nexit 1\n",
            "launcher exited 1",
            "PRIVATE_PREVIOUS_ERR",
        ),
        (
            "kickoff-echo",
            "cat >&2\nexit 1\n",
            "launcher exited 1",
            "Sole recovery owner: host:local",
        ),
        (
            "pause-reason",
            "printf 'Error: codex is paused until 2099-01-01T00:00:00+00:00, "
            'reason "PRIVATE_PAUSE_NOTE", see ~/.config/slopmeister/models.toml\\n\' >&2\nexit 1\n',
            "Error: codex is paused until 2099-01-01T00:00:00+00:00, "
            "reason [redacted], see ~/.config/slopmeister/models.toml",
            "PRIVATE_PAUSE_NOTE",
        ),
    ]
    for name, body, expected_error, forbidden in cases:
        case_dir = tmp_path / name
        case_dir.mkdir()
        _workspace, orca_log = _setup_environment(case_dir, monkeypatch, body)
        assert host_meter.main(["run"]) == 1
        captured = capsys.readouterr()
        row = json.loads(captured.out)["actions"][0]
        assert (row["action"], row["error"], row["manager_notified"]) == (
            "redispatch-failed",
            expected_error,
            True,
        )
        sent = [json.loads(line) for line in orca_log.read_text().splitlines()]
        assert len(sent) == 1 and f"Error: {expected_error}\n" in sent[0]["stdin"]
        assert forbidden not in captured.out + captured.err + sent[0]["stdin"]
        assert host_meter.main(["run"]) == 0
        assert json.loads(capsys.readouterr().out)["actions"][0]["reason"] == "already-handled"
        assert len(orca_log.read_text().splitlines()) == 1


def test_prelaunch_stale_session_skips_redispatch(tmp_path: Path, monkeypatch):
    """Identity changing between evaluation and dispatch returns stale-session without launch."""
    _workspace, orca_log = _setup_environment(tmp_path, monkeypatch)
    reads = [0]
    orig_read = launch_identity.read

    def stale_second(ws: Path, *, own: bool = False):
        reads[0] += 1
        record = dict(orig_read(ws, own=own))
        return (
            {**record, "session_id": "00000000-0000-4000-8000-000000000099"}
            if reads[0] > 1
            else record
        )

    monkeypatch.setattr(launch_identity, "read", stale_second)
    out = host_meter.sweep(dry_run=False)
    assert out["actions"][0]["action"] == "stale-session"
    assert not orca_log.exists()
