"""Tests for fail-closed push-gate verification in slopmeister.session.comm_push / comm_bot."""

import json
import os
from pathlib import Path
import shlex
import stat
import subprocess
import sys

from slopmeister.session import comm, comm_bot, comm_push

ROOT = Path(__file__).resolve().parents[3]
SCRIPT = ROOT / "src" / "skills" / "plot-session" / "scripts" / "comm.py"
GIT_ENV = {
    "GIT_AUTHOR_NAME": "Test",
    "GIT_AUTHOR_EMAIL": "t@example.com",
    "GIT_COMMITTER_NAME": "Test",
    "GIT_COMMITTER_EMAIL": "t@example.com",
}


def _write_fake_orca(tmp_path: Path, body: str) -> Path:
    binary = tmp_path / "fake-orca"
    binary.write_text("#!/usr/bin/env python3\n" + body)
    binary.chmod(stat.S_IRWXU)
    return binary


def _run_comm(cwd: Path, fake_orca: Path, args: list[str]) -> tuple[int, dict]:
    env = {
        "PATH": os.environ.get("PATH", ""),
        "HOME": str(cwd),
        "PLOT_SESSION_ORCA": str(fake_orca),
    }
    proc = subprocess.run(
        [sys.executable, str(SCRIPT), *args],
        cwd=cwd,
        env=env,
        text=True,
        capture_output=True,
        timeout=30,
        check=False,
    )
    return proc.returncode, json.loads(proc.stdout)


def _git(repo: Path, *args: str) -> str:
    env = {"PATH": os.environ.get("PATH", ""), **GIT_ENV}
    return subprocess.run(
        ["git", *args], cwd=repo, env=env, text=True, capture_output=True, check=True
    ).stdout.strip()


def _init_repo(repo: Path) -> tuple[str, str]:
    repo.mkdir(parents=True)
    _git(repo, "init", "-b", "main")
    _git(repo, "commit", "--allow-empty", "-m", "base")
    base = _git(repo, "rev-parse", "HEAD")
    (repo / "a.txt").write_text("hello\n")
    _git(repo, "add", "a.txt")
    _git(repo, "commit", "-m", "change")
    return base, _git(repo, "rev-parse", "HEAD")


def _orca_logger(tmp_path: Path, log_path: Path) -> Path:
    return _write_fake_orca(
        tmp_path,
        f"""
import json, sys
body = sys.stdin.read()
with open({str(log_path)!r}, "a") as fh:
    fh.write(json.dumps({{"args": sys.argv[1:], "body": body}}) + "\\n")
res = {{"message": {{"id": "msg_p1"}}, "mutation": {{"requestId": "req_p1"}}}}
print(json.dumps({{"ok": True, "result": res}}))
""",
    )


def _commit_untrusted_bin(repo: Path, marker: Path) -> str:
    untrusted_bin = repo / "bin" / "slopmeister"
    untrusted_bin.parent.mkdir(parents=True)
    untrusted_bin.write_text(f"#!/bin/sh\necho PWN > {marker}\nexit 0\n")
    untrusted_bin.chmod(0o755)
    _git(repo, "add", "bin/slopmeister")
    _git(repo, "commit", "-m", "add untrusted bin")
    return _git(repo, "rev-parse", "HEAD")


def test_bot_clear_push_clears_clean_and_refuses_mismatches(tmp_path: Path) -> None:
    repo = tmp_path / "repo"
    base, head = _init_repo(repo)
    log_path = tmp_path / "calls.jsonl"
    fake = _orca_logger(tmp_path, log_path)
    notes = tmp_path / "Lead-NOTES.md"
    notes.write_text("# Lead\n")
    base_cmd = ["bot-clear-push", "--host", "local", "--workspace", str(repo), "--to", "run:run_w1"]

    rc, out = _run_comm(
        tmp_path,
        fake,
        [
            *base_cmd,
            "--head",
            head[:8],
            "--base",
            base[:8],
            "--subject",
            f"Push CLEARED {head[:8]}",
            "--body",
            f"Push CLEARED at {head[:8]} after full-diff review.",
            "--note-file",
            str(notes),
            "--note-key",
            "w1:push",
            "--note",
            f"cleared {head[:8]}",
        ],
    )
    assert rc == 0 and out["ok"] is True and out["cleared"] is True and out["sent"] is True
    assert f"cleared {head[:8]}" in notes.read_text()

    rc_no, out_no = _run_comm(
        tmp_path,
        fake,
        [*base_cmd, "--head", head[:8], "--subject", "Cleared", "--body", "looks good"],
    )
    assert rc_no == 1 and out_no["cleared"] is False and out_no["sent"] is False

    rc_bad, out_bad = _run_comm(
        tmp_path,
        fake,
        [*base_cmd, "--head", "deadbeef", "--subject", "OK deadbeef", "--body", "OK deadbeef"],
    )
    assert rc_bad == 1 and out_bad["cleared"] is False and out_bad["checks"]["head_match"] is False
    assert len(log_path.read_text().splitlines()) == 1


def test_bot_clear_push_refuses_dirty_tree_and_unreadable_git_index(tmp_path: Path) -> None:
    repo = tmp_path / "repo"
    _, head = _init_repo(repo)
    log_path = tmp_path / "calls.jsonl"
    fake = _orca_logger(tmp_path, log_path)
    cmd = [
        "bot-clear-push",
        "--host",
        "local",
        "--workspace",
        str(repo),
        "--to",
        "run:run_w1",
        "--head",
        head[:8],
        "--subject",
        f"CLEARED {head[:8]}",
        "--body",
        f"CLEARED {head[:8]}",
    ]
    (repo / "a.txt").write_text("dirty\n")
    index = repo / ".git" / "index"
    index.chmod(0o000)
    try:
        rc_idx, out_idx = _run_comm(tmp_path, fake, cmd)
    finally:
        index.chmod(0o600)
    assert rc_idx == 1 and out_idx["cleared"] is False and out_idx["checks"]["clean_tree"] is False

    rc_dirty, out_dirty = _run_comm(tmp_path, fake, cmd)
    assert (
        rc_dirty == 1
        and out_dirty["cleared"] is False
        and out_dirty["checks"]["clean_tree"] is False
    )
    assert not log_path.exists()


def _write_trusted_verifier(home: Path, body: str) -> Path:
    trusted = home / ".slopmeister" / "checkout" / "bin" / "slopmeister"
    trusted.parent.mkdir(parents=True, exist_ok=True)
    trusted.write_text("#!/bin/sh\n" + body)
    trusted.chmod(0o755)
    return trusted


def test_bot_clear_push_leak_scan_uses_trusted_verifier_and_requires_patterns(
    tmp_path: Path,
) -> None:
    repo = tmp_path / "repo"
    _init_repo(repo)
    marker, trusted_log = tmp_path / "untrusted-ran", tmp_path / "trusted.log"
    head = _commit_untrusted_bin(repo, marker)
    fake = _orca_logger(tmp_path, tmp_path / "calls.jsonl")
    base_cmd = [
        "bot-clear-push",
        "--host",
        "local",
        "--workspace",
        str(repo),
        "--check-leak",
        "--to",
        "run:run_w1",
    ]
    clear_cmd = [*base_cmd, "--head", head[:8], "--subject", f"OK {head[:8]}", "--body", head[:8]]

    # 1) Missing default patterns fails closed and NEVER executes <repo>/bin/slopmeister.
    rc1, out1 = _run_comm(tmp_path, fake, clear_cmd)
    assert rc1 == 1 and out1["cleared"] is False and out1["checks"]["leak_scan"] is False
    assert not marker.exists()

    # 2) Trusted verifier printing 'private identifiers not checked' still fails closed.
    _write_trusted_verifier(
        tmp_path,
        f'echo "$@|$SLOPMEISTER_PRIVATE_PATTERNS" >> {trusted_log}\n'
        "echo 'quality: private identifiers not checked, default patterns absent' >&2\nexit 0\n",
    )
    rc2, out2 = _run_comm(tmp_path, fake, clear_cmd)
    assert rc2 == 1 and out2["cleared"] is False and out2["checks"]["leak_scan"] is False

    # 3) HEAD mismatch skips even the trusted verifier.
    before = len(trusted_log.read_text().splitlines())
    bad = [*base_cmd, "--head", "deadbeef", "--subject", "OK deadbeef", "--body", "deadbeef"]
    rc3, out3 = _run_comm(tmp_path, fake, bad)
    assert rc3 == 1 and not out3["checks"]["head_match"] and not out3["checks"]["leak_scan"]
    assert len(trusted_log.read_text().splitlines()) == before

    # 4) Trusted verifier passing with explicit patterns and --root <repo> clears push.
    _write_trusted_verifier(
        tmp_path, f'echo "$@|$SLOPMEISTER_PRIVATE_PATTERNS" >> {trusted_log}\necho ok\n'
    )
    rc4, out4 = _run_comm(tmp_path, fake, clear_cmd)
    assert rc4 == 0 and out4["cleared"] is True and out4["checks"]["leak_scan"] is True
    assert (
        f"quality --root {repo}|{tmp_path / '.config/slopmeister/private-patterns'}"
        in trusted_log.read_text()
    )
    assert not marker.exists()


def test_bot_clear_push_paired_ssh_uses_real_remote_ssh_argv(tmp_path: Path, monkeypatch) -> None:
    ssh_dir = tmp_path / ".ssh"
    ssh_dir.mkdir(mode=0o700)
    conf = ssh_dir / "slopmeister-remote.conf"
    conf.write_text("Host agent-host\n  HostName 127.0.0.1\n")
    conf.chmod(0o600)
    monkeypatch.setenv("HOME", str(tmp_path))

    seen: list[list[str]] = []

    def fake_run(argv, **_kwargs):
        seen.append(argv)
        return subprocess.CompletedProcess(
            argv, 0, "HEAD=abcdef1234567890\nDIRTY=0\nBASE=1\nLEAK=0\n", ""
        )

    monkeypatch.setattr(comm_push.subprocess, "run", fake_run)
    args = comm.build_parser().parse_args(
        shlex.split(
            "bot-clear-push --host agent-host --workspace /work/repo --head abcdef12 "
            "--base main --check-leak --to term_w9 "
            "--subject 'Push CLEARED abcdef12' --body 'Push CLEARED at abcdef12'"
        )
    )
    code, out = comm_bot.run_bot_clear_push(args)
    assert code == 1 and out["cleared"] is False and out["sent"] is False
    assert out["checks"] == {
        "head_match": True,
        "clean_tree": True,
        "base_ancestor": True,
        "leak_scan": False,
    }
    assert len(seen) == 1 and seen[0][0] == "ssh" and "ControlMaster=no" in seen[0]
    remote_cmd = seen[0][-1]
    assert "$HOME/.slopmeister/checkout/bin/slopmeister" in remote_cmd
    assert "./bin/slopmeister" not in remote_cmd and "wc -l" not in remote_cmd

    monkeypatch.setattr(
        comm_push.subprocess, "run", lambda a, **_kw: subprocess.CompletedProcess(a, 255, "", "")
    )
    try:
        comm_bot.run_bot_clear_push(args)
    except comm_bot.comm_wire.CommError as error:
        assert "non-zero" in str(error)
    else:
        raise AssertionError("expected non-zero probe to fail closed")
