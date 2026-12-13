"""Late confirmation promotes a prepared launch without opening a second terminal."""

from __future__ import annotations

import json
import os
from pathlib import Path
import time
import uuid

import pytest

from slopmeister.launch import cli, confirm, confirm_late, model
from slopmeister.session import launch_identity
from slopmeister.threads import occupants
from tests.integration.launch.helpers import declare
from tests.support.repos import git


def _repo_and_worktree(tmp_path: Path, name: str = "demo-late") -> tuple[Path, Path]:
    repo = tmp_path / "repo"
    repo.mkdir()
    git(repo, "init", "-q", "-b", "main")
    (repo / "README.md").write_text("hi\n")
    git(repo, "add", "README.md")
    git(repo, "commit", "-qm", "init")
    wt = repo / ".worktrees" / name
    wt.parent.mkdir()
    git(repo, "worktree", "add", "-q", "-b", name, str(wt), "HEAD")
    return repo, wt


def _write_private(path: Path, text: str, mode: int = 0o600) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text)
    path.chmod(mode)


def _setup_state(
    monkeypatch: pytest.MonkeyPatch,
    root: Path,
    wt: Path,
    tool: str,
    spec: tuple[str, str],
) -> Path:
    kickoff, exec_line = spec
    name = wt.name
    state_dir = root / "state"
    monkeypatch.setenv("PLOT_SESSION_STATE_DIR", str(state_dir))
    plots = declare(root / "plots", "demo", "inject")
    monkeypatch.setenv("PLOT_DECLARATIONS", str(plots))
    launch_identity.write(wt, (name, tool, None))
    _write_private(state_dir / f"{name}.md", kickoff + "\n", 0o600)
    cmd = f"#!/bin/zsh -l\ncd '{wt}' && exec {exec_line}\n"
    _write_private(state_dir / f"{name}.command", cmd, 0o700)
    return state_dir


def _fake_claude_bin(monkeypatch: pytest.MonkeyPatch, tmp_path: Path) -> None:
    fake_bin = tmp_path / "bin" / "claude"
    fake_bin.parent.mkdir()
    fake_bin.write_text("#!/bin/sh\nexit 0\n")
    fake_bin.chmod(0o755)
    monkeypatch.setenv("PATH", f"{fake_bin.parent}:{os.environ.get('PATH', '')}")


def _claude_transcript(claude_root: Path, wt: Path, session_id: str, kickoff: str) -> Path:
    slug = str(wt.resolve()).replace("/", "-").replace(".", "-")
    path = claude_root / "projects" / slug / f"{session_id}.jsonl"
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps({"type": "user", "message": {"content": kickoff}}) + "\n")
    return path


def _codex_rollout(codex_home: Path, wt: Path, thread_id: str, kickoff: str) -> Path:
    day = time.strftime("%Y/%m/%d", time.gmtime())
    path = codex_home / "sessions" / day / f"rollout-2026-12-13T01-00-00-{thread_id}.jsonl"
    path.parent.mkdir(parents=True, exist_ok=True)
    meta = {"type": "session_meta", "payload": {"cwd": str(wt.resolve())}}
    msg = {
        "type": "response_item",
        "payload": {
            "type": "message",
            "role": "user",
            "content": [{"type": "input_text", "text": kickoff}],
        },
    }
    path.write_text(json.dumps(meta) + "\n" + json.dumps(msg) + "\n")
    return path


def test_late_confirm_promotes_claude_identity_and_is_idempotent(monkeypatch, tmp_path, capsys):
    """Bug: a Claude worker paused on first-run onboarding stays prepared and blocks review."""
    repo, wt = _repo_and_worktree(tmp_path)
    sid, kickoff, claude_root = str(uuid.uuid4()), "Mode: spine\n\nShip the fix.", tmp_path / "cl"
    _setup_state(
        monkeypatch,
        tmp_path,
        wt,
        "claude",
        (
            kickoff,
            f"env CLAUDE_CONFIG_DIR='{claude_root}' claude --remote-control=demo-late "
            f"--session-id {sid} -- prompt",
        ),
    )
    monkeypatch.setenv("CLAUDE_CONFIG_DIR", str(tmp_path / "other-profile"))
    transcript = _claude_transcript(claude_root, wt, sid, kickoff)
    _fake_claude_bin(monkeypatch, tmp_path)
    monkeypatch.setattr(confirm, "_pids", lambda launch: [4242])
    monkeypatch.setattr(occupants, "cwd", lambda pid: str(wt.resolve()))
    monkeypatch.setattr(confirm, "_registered", lambda launch, pid, *_: pid == 4242)

    with pytest.raises(ValueError, match="not confirmed"):
        launch_identity.read(wt, "claude", own=False)

    code, opened = cli.run([str(repo), "demo", "demo-late", "--confirm", "--confirm-timeout", "5"])
    out = capsys.readouterr().out
    assert code == 0 and not opened and "launcher identity: confirmed" in out
    assert str(transcript) in out
    assert launch_identity.read(wt, "claude", own=False)["session_id"] == sid

    monkeypatch.setattr(confirm, "_pids", lambda launch: [])
    code2, opened2 = cli.run([str(repo), "demo", "demo-late", "--confirm"])
    assert code2 == 0 and not opened2 and "already confirmed" in capsys.readouterr().out


def test_late_confirm_promotes_codex_identity_using_saved_codex_home(monkeypatch, tmp_path, capsys):
    """Bug: Codex late confirm ignores saved CODEX_HOME or admits stale pre-command rollouts."""
    repo, wt = _repo_and_worktree(tmp_path, "demo-codex")
    kickoff, saved_home = "demo-codex\n\nMode: spine\n\nFix it.", tmp_path / "saved-codex"
    monkeypatch.setenv("CODEX_HOME", str(tmp_path / "ambient-codex"))
    state_dir = _setup_state(
        monkeypatch,
        tmp_path,
        wt,
        "codex",
        (kickoff, f"env CODEX_HOME='{saved_home}' codex --no-daemon -C '{wt}' -- prompt"),
    )
    cmd_mtime = (state_dir / "demo-codex.command").stat().st_mtime
    stale = _codex_rollout(saved_home, wt, "019d9e00-0000-7000-8000-000000000000", kickoff)
    os.utime(stale, (cmd_mtime - 1.0, cmd_mtime - 1.0))

    monkeypatch.setattr(confirm, "_pgrep", lambda pattern: [5151])
    monkeypatch.setattr(occupants, "process_text", lambda pid, fmt: f"codex --no-daemon -C {wt}")
    monkeypatch.setattr(occupants, "cwd", lambda pid: str(wt.resolve()))
    monkeypatch.setattr(model, "pause", lambda _: None)

    code_stale, _ = cli.run(
        [str(repo), "demo", "demo-codex", "--confirm", "--confirm-timeout", "1"]
    )
    assert code_stale == 1 and "kickoff undelivered" in capsys.readouterr().err

    thread_id = "019d9e00-1111-7222-8333-444455556666"
    fresh = _codex_rollout(saved_home, wt, thread_id, kickoff)
    os.utime(fresh, (cmd_mtime + 2.0, cmd_mtime + 2.0))
    code, opened = cli.run([str(repo), "demo", "demo-codex", "--confirm", "--confirm-timeout", "5"])
    out = capsys.readouterr().out
    assert code == 0 and not opened and f"thread id: {thread_id}" in out and "resume:" not in out
    assert launch_identity.read(wt, "codex", own=False)["session_id"] == thread_id


def test_late_confirm_directory_session(monkeypatch, tmp_path):
    """Directory sessions confirm via --confirm --directory without requiring a repository."""
    sessions = tmp_path / "sessions"
    wt = sessions / "demo-dir"
    wt.mkdir(parents=True)
    monkeypatch.setattr(confirm_late, "session_root", lambda: sessions)
    monkeypatch.setattr("slopmeister.launch.target.session_root", lambda: sessions)

    kickoff, codex_home = "demo-dir\n\nMode: freeform\n\nCheck.", tmp_path / "codex-home"
    monkeypatch.setenv("CODEX_HOME", str(codex_home))
    state_dir = _setup_state(
        monkeypatch,
        tmp_path,
        wt,
        "codex",
        (kickoff, f"env CODEX_HOME='{codex_home}' codex --no-daemon -C '{wt}' -- prompt"),
    )
    cmd_mtime = (state_dir / "demo-dir.command").stat().st_mtime
    thread_id = "019d9e00-aaaa-7bbb-8ccc-dddddddddddd"
    fresh = _codex_rollout(codex_home, wt, thread_id, kickoff)
    os.utime(fresh, (cmd_mtime + 2.0, cmd_mtime + 2.0))
    monkeypatch.setattr(confirm, "_pids", lambda launch: [6161])
    monkeypatch.setattr(occupants, "cwd", lambda pid: str(wt.resolve()))

    code, opened = cli.run(
        ["demo", "demo-dir", "--confirm", "--directory", "--confirm-timeout", "5"]
    )
    assert code == 0 and not opened
    assert launch_identity.read(wt, "codex", own=False)["session_id"] == thread_id


def test_late_confirm_refuses_duplicate_processes_and_mismatched_kickoff(monkeypatch, tmp_path):
    """Bug: --confirm credits one of two processes or confirms when kickoff never arrived."""
    repo, wt = _repo_and_worktree(tmp_path, "demo-dup")
    kickoff, codex_home = "demo-dup\n\nMode: spine\n\nReal kickoff.", tmp_path / "codex-home"
    monkeypatch.setenv("CODEX_HOME", str(codex_home))
    state_dir = _setup_state(
        monkeypatch,
        tmp_path,
        wt,
        "codex",
        (kickoff, f"env CODEX_HOME='{codex_home}' codex --no-daemon -C '{wt}' -- prompt"),
    )
    cmd_mtime = (state_dir / "demo-dup.command").stat().st_mtime
    monkeypatch.setattr(model, "pause", lambda _: None)

    monkeypatch.setattr(confirm, "_pids", lambda launch: [111, 222])
    code, _ = cli.run([str(repo), "demo", "demo-dup", "--confirm", "--confirm-timeout", "2"])
    assert code == 1

    mismatch = _codex_rollout(
        codex_home, wt, "019d9e00-1111-7222-8333-000000000000", "different text"
    )
    os.utime(mismatch, (cmd_mtime + 2.0, cmd_mtime + 2.0))
    monkeypatch.setattr(confirm, "_pids", lambda launch: [111])
    monkeypatch.setattr(occupants, "cwd", lambda pid: str(wt.resolve()))
    code2, _ = cli.run([str(repo), "demo", "demo-dup", "--confirm", "--confirm-timeout", "2"])
    assert code2 == 1
    with pytest.raises(ValueError, match="not confirmed"):
        launch_identity.read(wt, "codex", own=False)


def test_late_confirm_refuses_unsafe_state_and_wrong_workspace_command(
    monkeypatch, tmp_path, capsys
):
    """Security: --confirm refuses group-readable files, state inside workspace and wrong cwd."""
    repo, wt = _repo_and_worktree(tmp_path, "demo-sec")
    sid = str(uuid.uuid4())
    state_dir = _setup_state(
        monkeypatch,
        tmp_path,
        wt,
        "claude",
        ("Mode: spine\n\nCheck.", f"env claude --session-id {sid}"),
    )

    (state_dir / "demo-sec.md").chmod(0o640)
    assert cli.run([str(repo), "demo", "demo-sec", "--confirm"])[0] == 1
    assert "unsafe saved kickoff" in capsys.readouterr().err
    (state_dir / "demo-sec.md").chmod(0o600)

    _write_private(
        state_dir / "demo-sec.command",
        f"#!/bin/zsh -l\ncd '{tmp_path / 'other'}' && exec env claude --session-id {sid}\n",
        0o700,
    )
    assert cli.run([str(repo), "demo", "demo-sec", "--confirm"])[0] == 1
    assert "belongs to another workspace" in capsys.readouterr().err

    _write_private(
        state_dir / "demo-sec.command",
        f"#!/bin/zsh -l\ncd '{wt}' && exec env claude --session-id not-a-uuid\n",
        0o700,
    )
    assert cli.run([str(repo), "demo", "demo-sec", "--confirm"])[0] == 1
    assert "no valid Claude session id" in capsys.readouterr().err

    inside = wt / "state"
    _write_private(inside / "demo-sec.md", "Mode: spine\n\nCheck.\n", 0o600)
    _write_private(inside / "demo-sec.command", f"#!/bin/zsh -l\ncd '{wt}' && exec env\n", 0o700)
    monkeypatch.setenv("PLOT_SESSION_STATE_DIR", str(inside))
    assert cli.run([str(repo), "demo", "demo-sec", "--confirm"])[0] == 1
    assert "state directory lies inside workspace" in capsys.readouterr().err


def test_late_confirm_refuses_symlinked_workspace_and_non_prepared_identity(
    monkeypatch, tmp_path, capsys
):
    """Security: --confirm refuses symlinked workspaces, missing/malformed identity and --host."""
    repo, wt = _repo_and_worktree(tmp_path, "example-app-sym")
    plots = declare(tmp_path / "plots", "example-app", "inject")
    monkeypatch.setenv("PLOT_DECLARATIONS", str(plots))
    monkeypatch.setenv("PLOT_SESSION_STATE_DIR", str(tmp_path / "state"))

    assert cli.run([str(repo), "example-app", "example-app-sym", "--confirm"])[0] == 1
    assert "cannot read launcher identity" in capsys.readouterr().err

    id_path = launch_identity.path(wt)
    id_path.parent.mkdir(parents=True, exist_ok=True)
    id_path.parent.chmod(0o700)
    id_path.write_text(
        json.dumps(
            {
                "version": 1,
                "workspace": str(wt.resolve()),
                "task": "example-app-sym",
                "tool": "claude",
                "state": "other",
            }
        )
    )
    id_path.chmod(0o600)
    assert cli.run([str(repo), "example-app", "example-app-sym", "--confirm"])[0] == 1
    assert "not in prepared state" in capsys.readouterr().err

    real_dir = tmp_path / "real"
    real_dir.mkdir()
    sym = repo / ".worktrees" / "example-app-link"
    sym.symlink_to(real_dir)
    assert cli.run([str(repo), "example-app", "example-app-link", "--confirm"])[0] == 1
    assert "symlinked workspace" in capsys.readouterr().err

    monkeypatch.setattr(cli.remote, "launch", lambda *_: pytest.fail("--confirm must not SSH"))
    assert (
        cli.main([str(repo), "example-app", "example-app-sym", "--confirm", "--host", "remote"])
        == 2
    )

    monkeypatch.setenv(confirm.WAIT_ENV, "not-a-number")
    # Abandon validates no confirmation wait env var.
    launch_ab = cli._validate(
        [
            str(repo),
            "example-app",
            "example-app-sym",
            "--abandon",
            "--handoff",
            str(wt / "notes.md"),
        ]
    )
    assert launch_ab.abandon
