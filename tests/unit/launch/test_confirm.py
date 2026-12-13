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


def test_wait_budget_precedence_and_env_validation(monkeypatch):
    """CLI --confirm-timeout overrides SLOPMEISTER_LAUNCH_WAIT_SECONDS, which overrides default."""
    from slopmeister.launch.model import Stop

    launch = Launch("demo", "demo-w", "repo")
    monkeypatch.delenv(confirm.WAIT_ENV, raising=False)
    assert confirm.wait_budget(launch, 60) == 60

    monkeypatch.setenv(confirm.WAIT_ENV, "180")
    assert confirm.wait_budget(launch, 60) == 180

    launch.confirm_timeout = 45
    assert confirm.wait_budget(launch, 60) == 45

    launch.confirm_timeout = None
    for bad in ("0", "-1", "3601", "fast", "12.5"):
        monkeypatch.setenv(confirm.WAIT_ENV, bad)
        with pytest.raises(Stop, match=confirm.WAIT_ENV):
            confirm.wait_budget(launch, 60)


def test_claude_timeout_messages_respect_wait_budget_and_print_confirm_command(
    monkeypatch, tmp_path
):
    """Bug: slow first-run Claude startup gives no configurable wait or --confirm command."""
    from slopmeister.launch import model
    from slopmeister.launch.model import Stop

    polls: list[float] = []
    monkeypatch.setenv("PLOT_SESSION_STATE_DIR", str(tmp_path))
    monkeypatch.setenv(confirm.WAIT_ENV, "12")
    monkeypatch.setattr(model, "pause", polls.append)

    launch = Launch("demo", "demo-worker", "/repo", tool="claude", wt=tmp_path, session_id="s1")
    launch.repo, launch.claude_root = Path("/repo"), tmp_path
    monkeypatch.setattr(confirm, "_registered", lambda *_: False)
    with pytest.raises(Stop) as reg_stop:
        confirm.claude(launch, Delivery(pid=1))
    assert round(sum(polls), 6) == 12
    assert "theme/security" in reg_stop.value.text
    assert "bin/slopmeister plot-session '/repo' demo demo-worker --confirm" in reg_stop.value.text

    polls.clear()
    launch.confirm_timeout = 7
    monkeypatch.setattr(confirm, "_registered", lambda *_: True)
    with pytest.raises(Stop) as tr_stop:
        confirm.claude(launch, Delivery(pid=1))
    assert round(sum(polls), 6) == 7 and "within 7s" in tr_stop.value.text
    assert "bin/slopmeister plot-session '/repo' demo demo-worker --confirm" in tr_stop.value.text


def test_codex_directory_timeout_prints_confirm_directory_command(monkeypatch, tmp_path):
    """Bug: Codex directory timeout lacks a configurable wait and --confirm --directory hint."""
    from slopmeister.launch import model
    from slopmeister.launch.model import Stop

    polls: list[float] = []
    monkeypatch.setenv("PLOT_SESSION_STATE_DIR", str(tmp_path))
    monkeypatch.setenv("CODEX_HOME", str(tmp_path / "codex"))
    monkeypatch.setattr(model, "pause", polls.append)
    launch = Launch("demo", "demo-dir", "", tool="codex", wt=tmp_path, confirm_timeout=5)
    launch.directory_requested = True
    with pytest.raises(Stop) as cx_stop:
        confirm.codex(launch, Delivery(pid=2), marker=1_800_000_000.0)
    assert round(sum(polls), 6) == 5
    assert "bin/slopmeister plot-session demo demo-dir --confirm --directory" in cx_stop.value.text


def test_confirm_late_command_parser_and_private_file_checks(tmp_path):
    """Unit checks for confirm_late helpers: UUID parsing, CLAUDE_CONFIG_DIR and 0600 guard."""
    import uuid

    from slopmeister.launch import confirm_late
    from slopmeister.launch.model import Stop

    sid = str(uuid.uuid4())
    parsed_id, root = confirm_late._claude_from_command(
        f"#!/bin/zsh -l\ncd /wt && exec env CLAUDE_CONFIG_DIR='/p/cl' claude --session-id {sid}\n"
    )
    assert parsed_id == sid and root == Path("/p/cl")

    parsed_id2, root2 = confirm_late._claude_from_command(
        f"#!/bin/zsh -l\ncd /wt && exec env -u CLAUDE_CONFIG_DIR claude --resume {sid}\n"
    )
    assert parsed_id2 == sid and root2 is None

    for bad in ("#!/bin/zsh -l\ncd /wt && exec env claude --session-id bad\n", "cd /wt && exec '"):
        with pytest.raises(Stop, match="--confirm refused"):
            confirm_late._claude_from_command(bad)

    secret = tmp_path / "kickoff.md"
    secret.write_text("hi")
    secret.chmod(0o600)
    assert confirm_late._private_bytes(secret, "saved kickoff")[0] == b"hi"
    secret.chmod(0o644)
    with pytest.raises(Stop, match="unsafe saved kickoff"):
        confirm_late._private_bytes(secret, "saved kickoff")
    with pytest.raises(Stop, match="missing saved kickoff"):
        confirm_late._private_bytes(tmp_path / "absent.md", "saved kickoff")


def test_deliver_refuses_if_worker_exits_replaces_or_duplicates_during_polling(
    monkeypatch, tmp_path
):
    """Security: delivery must re-verify the exact single occupant right before returning."""
    from slopmeister.launch.model import Stop
    from slopmeister.threads import occupants

    wt = tmp_path / "wt"
    wt.mkdir()
    for final_pids in ([], [999], [100, 101]):
        calls = iter([[100], final_pids])
        monkeypatch.setattr(confirm, "_pids", lambda _launch, c=calls: next(c))
        monkeypatch.setattr(occupants, "cwd", lambda _pid: str(wt.resolve()))
        monkeypatch.setattr(confirm, "codex", lambda _l, _d, _m: None)
        launch = Launch("demo", "demo-w", "/repo", tool="codex", wt=wt)
        with pytest.raises(Stop, match="exited or changed during confirmation"):
            confirm.deliver(launch, marker=0.0)


def test_codex_confirm_refuses_ambiguous_matching_rollouts(monkeypatch, tmp_path):
    """Security: two matching rollouts for the same workspace and kickoff refuse confirmation."""
    from slopmeister.launch import model
    from slopmeister.launch.model import Stop

    wt = tmp_path / "wt"
    wt.mkdir()
    marker = 1_800_000_000.0
    day = datetime.fromtimestamp(marker, tz=UTC).strftime("%Y/%m/%d")
    sessions = tmp_path / "sessions" / day
    sessions.mkdir(parents=True)
    meta = json.dumps({"type": "session_meta", "payload": {"cwd": str(wt)}})
    msg = json.dumps(
        {
            "type": "response_item",
            "payload": {
                "type": "message",
                "role": "user",
                "content": [{"type": "input_text", "text": "same kickoff"}],
            },
        }
    )
    for sid in ("aaa-1", "bbb-2"):
        p = sessions / f"rollout-2027-01-15T08-00-01-{sid}.jsonl"
        p.write_text(f"{meta}\n{msg}\n")
        os.utime(p, (marker + 5, marker + 5))
    monkeypatch.setenv("CODEX_HOME", str(tmp_path))
    monkeypatch.setattr(model, "pause", lambda _: None)
    launch = Launch("demo", "demo-w", "/repo", tool="codex", wt=wt, kickoff="same kickoff")
    with pytest.raises(Stop, match="more than one Codex rollout matches"):
        confirm.codex(launch, Delivery(pid=2), marker)


def test_opencode_confirm_checks_after_final_poll_step(monkeypatch, tmp_path):
    """Bug: OpenCode slept on its final poll interval without checking evidence afterwards."""
    from slopmeister.launch import model
    from slopmeister.opencode import launch as oc_launch
    from slopmeister.opencode import native as oc_native

    monkeypatch.setenv("PLOT_SESSION_STATE_DIR", str(tmp_path))
    monkeypatch.setattr(model, "pause", lambda _: None)
    steps = list(model.poll_steps(1))
    attempts = [0]

    def fake_find(_store, _kickoff, _since):
        attempts[0] += 1
        if attempts[0] <= len(steps):
            raise oc_native.Blocked("not yet", "waiting", "retry")
        return None, {"session": "oc-1", "directory": str(tmp_path), "models": []}

    monkeypatch.setattr(oc_native, "find", fake_find)
    launch = Launch("demo", "demo-oc", "/repo", tool="opencode", wt=tmp_path, kickoff="go")
    delivery = Delivery(pid=3)
    oc_launch.confirm(launch, delivery, marker=100.0, wait=1)
    assert delivery.session == "oc-1" and attempts[0] == len(steps) + 1


def test_claude_registration_bounds_slow_probes_within_deadline(monkeypatch, tmp_path):
    """Bug: slow _registered probes exceeded --confirm-timeout because only sleeps were budgeted."""
    from slopmeister.launch import model
    from slopmeister.launch.model import Stop

    now = [0.0]
    timeouts: list[float] = []

    def fake_registered(_launch, _pid, timeout=30.0):
        timeouts.append(timeout)
        now[0] += min(0.4, timeout)
        return False

    monkeypatch.setattr(confirm.time, "monotonic", lambda: now[0])
    monkeypatch.setattr(model, "pause", lambda sec: now.__setitem__(0, now[0] + sec))
    monkeypatch.setattr(confirm, "_registered", fake_registered)
    launch = Launch("demo", "demo-slow", "/repo", tool="claude", wt=tmp_path, confirm_timeout=1)
    with pytest.raises(Stop, match="after ~1s"):
        confirm.claude(launch, Delivery(pid=77))
    assert now[0] <= 1.05 and all(t <= 1.0 for t in timeouts) and len(timeouts) <= 3


def test_codex_refuses_stale_rollout_modified_by_later_event(monkeypatch, tmp_path):
    """Security: appending an event to an older rollout must not promote a stale thread."""
    from slopmeister.launch import model
    from slopmeister.launch.model import Stop

    wt = tmp_path / "wt"
    wt.mkdir()
    marker = 1_800_000_000.0
    day = datetime.fromtimestamp(marker, tz=UTC).strftime("%Y/%m/%d")
    sessions = tmp_path / "sessions" / day
    sessions.mkdir(parents=True)
    old_iso = datetime.fromtimestamp(marker - 30, tz=UTC).isoformat().replace("+00:00", "Z")
    new_iso = datetime.fromtimestamp(marker + 10, tz=UTC).isoformat().replace("+00:00", "Z")
    stale = sessions / "rollout-2027-01-15T07-59-30-stale-id.jsonl"
    stale.write_text(
        json.dumps({"timestamp": old_iso, "type": "session_meta", "payload": {"cwd": str(wt)}})
        + "\n"
        + json.dumps(
            {
                "timestamp": old_iso,
                "type": "response_item",
                "payload": {
                    "type": "message",
                    "role": "user",
                    "content": [{"type": "input_text", "text": "same kickoff"}],
                },
            }
        )
        + "\n"
        + json.dumps({"timestamp": new_iso, "type": "event_msg", "payload": {"type": "complete"}})
        + "\n"
    )
    os.utime(stale, (marker + 10, marker + 10))
    monkeypatch.setenv("PLOT_SESSION_STATE_DIR", str(tmp_path))
    monkeypatch.setenv("CODEX_HOME", str(tmp_path))
    monkeypatch.setattr(model, "pause", lambda _: None)
    launch = Launch(
        "demo", "demo-w", "/repo", tool="codex", wt=wt, kickoff="same kickoff", confirm_timeout=1
    )
    with pytest.raises(Stop, match="kickoff undelivered"):
        confirm.codex(launch, Delivery(pid=2), marker)
