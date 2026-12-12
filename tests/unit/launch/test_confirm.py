"""Delivery is credited only to the new process in the workspace and to the exact kickoff."""

from datetime import UTC, datetime
import json
import os
from pathlib import Path
import subprocess

import pytest

from slopmeister.launch import confirm
from slopmeister.launch.model import INBOX_NOTICE, Delivery, Launch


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


def test_claude_and_codex_poll_budgets_preserve_total_timeouts(monkeypatch, tmp_path):
    """Shortening initial poll sleeps must keep the exact total timeout budgets."""
    from slopmeister.launch import model
    from slopmeister.launch.model import Delivery, Stop

    polls: list[float] = []
    monkeypatch.setenv("PLOT_SESSION_STATE_DIR", str(tmp_path))
    monkeypatch.setattr(model, "pause", polls.append)

    launch = Launch(
        "example-client",
        "example-client-worker",
        "repo",
        tool="claude",
        wt=tmp_path,
        session_id="s1",
    )
    launch.claude_root = tmp_path
    monkeypatch.setattr(confirm, "_registered", lambda *_: False)
    with pytest.raises(Stop, match="not yet registered"):
        confirm.claude(launch, Delivery(pid=1))
    assert round(sum(polls), 6) == confirm.REGISTRATION_POLL * 2 and polls[0] < 1

    polls.clear()
    monkeypatch.setattr(confirm, "_registered", lambda *_: True)
    with pytest.raises(Stop, match="kickoff undelivered"):
        confirm.claude(launch, Delivery(pid=1))
    assert round(sum(polls), 6) == confirm.TRANSCRIPT_POLL and polls[0] < 1

    polls.clear()
    codex_launch = Launch(
        "example-client", "example-client-worker", "repo", tool="codex", wt=tmp_path
    )
    monkeypatch.setenv("CODEX_HOME", str(tmp_path / "codex"))
    with pytest.raises(Stop, match="kickoff undelivered"):
        confirm.codex(codex_launch, Delivery(pid=2), marker=1_800_000_000.0)
    assert round(sum(polls), 6) == confirm.ROLLOUT_POLL and polls[0] < 1


def test_claude_direct_slug_lookup_and_fallback(tmp_path):
    """Direct path lookup finds transcripts first and falls back to rglob."""
    wt = tmp_path / "work.dir"
    wt.mkdir()
    projects = tmp_path / "projects"
    slug = str(wt).replace("/", "-").replace(".", "-")
    direct = projects / slug / "sid-1.jsonl"
    direct.parent.mkdir(parents=True)
    direct.write_text("{}\n")
    launch = Launch(
        "example-client", "example-client-w", "repo", tool="claude", wt=wt, session_id="sid-1"
    )
    launch.claude_root = tmp_path
    assert confirm._claude_transcript(launch) == direct

    direct.unlink()
    other = projects / "other-slug" / "sid-1.jsonl"
    other.parent.mkdir(parents=True)
    other.write_text("{}\n")
    assert confirm._claude_transcript(launch) == other


def test_codex_date_folder_lookup_and_fallback(tmp_path, monkeypatch):
    """Date-folder lookup yields today's rollout first and still falls back past unrelated ones."""
    marker = 1_800_000_000.0
    day = datetime.fromtimestamp(marker, tz=UTC).strftime("%Y/%m/%d")
    sessions = tmp_path / "sessions"
    dated = sessions / day / "rollout-2027-01-15T08-00-01-abc.jsonl"
    dated.parent.mkdir(parents=True)
    dated.write_text(
        json.dumps({"type": "session_meta", "payload": {"cwd": str(tmp_path / "other")}}) + "\n"
    )
    os.utime(dated, (marker + 5, marker + 5))
    assert list(confirm._codex_candidates(sessions, marker)) == [dated]

    wt = tmp_path / "work"
    wt.mkdir()
    weird = sessions / "2020/01/01/rollout-2027-01-15T08-00-01-def-session.jsonl"
    weird.parent.mkdir(parents=True)
    meta = json.dumps({"type": "session_meta", "payload": {"cwd": str(wt)}})
    msg = json.dumps(
        {
            "type": "response_item",
            "payload": {
                "type": "message",
                "role": "user",
                "content": [{"type": "input_text", "text": "hello kickoff"}],
            },
        }
    )
    weird.write_text(f"{meta}\n{msg}\n")
    os.utime(weird, (marker + 4, marker + 4))
    assert list(confirm._codex_candidates(sessions, marker)) == [dated, weird]

    monkeypatch.setenv("CODEX_HOME", str(tmp_path))
    launch = Launch(
        "example-client", "example-client-w", "repo", tool="codex", wt=wt, kickoff="hello kickoff"
    )
    delivery = Delivery(pid=2)
    confirm.codex(launch, delivery, marker)
    assert delivery.evidence == str(weird) and delivery.session == "def-session"
