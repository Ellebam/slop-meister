"""Delivery is credited only to the new process in the workspace and to the exact kickoff."""

import json
from pathlib import Path
import subprocess

import pytest

from slopmeister.launch import confirm
from slopmeister.launch.model import INBOX_NOTICE, Launch


def test_codex_pid_ignores_existing_and_sibling_processes(monkeypatch):
    """Bug: delivery either misses standalone Codex or credits a different worker."""
    launch = Launch("example-client", "example-client-worker", "repo", tool="codex")
    launch.wt = Path("/repo/.worktrees/example-client-worker")
    launch.codex_baseline = {100}
    seen = []

    def pgrep(pattern):
        seen.append(pattern)
        return [100, 101, 102] if pattern == "codex --no-daemon" else []

    def run(args, **_):
        pid = int(args[args.index("-p") + 1])
        root = launch.wt if pid != 102 else Path("/repo/.worktrees/example-client-other")
        return subprocess.CompletedProcess(args, 0, f"codex --no-daemon -C {root} -- prompt\n", "")

    monkeypatch.setattr(confirm, "_pgrep", pgrep)
    monkeypatch.setattr(confirm.subprocess, "run", run)
    assert confirm._pids(launch) == [101]
    assert seen == ["codex --no-daemon"]


@pytest.mark.parametrize(
    ("suffix", "found"), [("", True), (INBOX_NOTICE, True), (INBOX_NOTICE + " ", False)]
)
def test_transcripts_accept_only_the_launcher_inbox_notice(tmp_path, suffix, found):
    """Bug: a failed inbox setup leaves a live worker unconfirmed, or any suffix passes."""
    launch = Launch("example-client", "example-client-worker", "repo", tool="codex")
    launch.wt, launch.kickoff = tmp_path, "example-client-worker\n\nkick off"
    prompt = launch.kickoff + suffix
    claude = tmp_path / "claude.jsonl"
    claude.write_text(json.dumps({"type": "user", "message": {"content": prompt}}) + "\n")
    meta = {"type": "session_meta", "payload": {"cwd": str(tmp_path)}}
    content = [{"type": "input_text", "text": prompt}]
    message = {"type": "message", "role": "user", "content": content}
    codex = tmp_path / "codex.jsonl"
    rows = (meta, {"type": "response_item", "payload": message})
    codex.write_text("".join(json.dumps(row) + "\n" for row in rows))
    assert confirm._claude_record(claude, launch.kickoff) is found
    assert confirm._codex_record(codex, launch) is found
