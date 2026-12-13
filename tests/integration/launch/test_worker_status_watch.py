"""Drive the detached installed timer with a fake Orca runtime."""

import json
import os
from pathlib import Path
import subprocess
import sys
import time

from slopmeister.session import worker_status_progress as monitor
from slopmeister.session import worker_status_read as status
from slopmeister.session import worker_status_reminder as reminder
from tests.integration.install.installer_helpers import prepared

HANDLE = "term_fixture"
LOCAL = "11111111-1111-4111-8111-111111111111"
REMOTE = "22222222-2222-4222-8222-222222222222"

ORCA = """
from datetime import datetime, timezone
import json
import os
from pathlib import Path
import sys

root = Path(__file__).parent
CALLER = ("ORCA_AGENT_SESSION_ID", "ORCA_TERMINAL_HANDLE", "ORCA_BOT_TOOLS_TOKEN")
args = sys.argv[1:]
command = tuple(args[:2])
if command == ("worktree", "ps"):
    host = args[args.index("--environment") + 1]
    with (root / "reads").open("a") as out:
        out.write(host + "\\n")
    workers = json.loads((root / "workers.json").read_text())
    result = {"truncated": False, "worktrees": workers[host]}
elif command == ("bot", "list"):
    result = {"bots": [{"id": "bot-fixture", "name": "Lead"}]}
elif command == ("bot", "chats"):
    # Orca names the bot of the calling chat from that chat's session.
    if os.environ.get("ORCA_AGENT_SESSION_ID") != "chat-session":
        raise SystemExit("Name the bot with --bot, or run this from the bot's chat.")
    result = {"bot": "Lead", "chats": [{"id": "chat-session", "self": True}]}
elif command == ("automations", "create"):
    due = datetime.fromisoformat(args[args.index("--by") + 1])
    if due <= datetime.now(timezone.utc):
        raise SystemExit("--by must be in the future")
    with (root / "automations").open("a") as out:
        caller = sorted(set(os.environ) & set(CALLER))
        out.write(json.dumps({"argv": args, "cwd": os.getcwd(), "caller": caller}) + "\\n")
    (root / "pending").write_text("automation-fixture")
    result = {"automation": {"id": "automation-fixture"}}
elif command == ("automations", "show"):
    if not (root / "pending").exists():
        raise SystemExit("automation not found")
    result = {"automation": {"id": args[2]}}
elif command == ("automations", "remove"):
    with (root / "removed").open("a") as out:
        out.write(args[2] + "\\n")
    (root / "pending").unlink()
    result = {}
elif command == ("orchestration", "send"):
    with (root / "mail").open("a") as out:
        out.write(json.dumps(args) + "\\n")
    result = {}
else:
    raise SystemExit("unexpected command")
print(json.dumps({"ok": True, "result": result}))
"""


def wait_for(predicate):
    deadline = time.monotonic() + 12
    while time.monotonic() < deadline:
        if predicate():
            return
        time.sleep(0.03)
    raise AssertionError("timer did not reach the expected state")


def row(path, identifier, **fields):
    agent = {
        "orcaSessionId": identifier,
        "hasLivePty": True,
        "state": "working",
        "agentWait": None,
    } | fields
    return {"path": str(path), "agents": [agent]}


def fake_orca(root):
    fake = root / "orca"
    fake.write_text(f"#!{sys.executable}\n{ORCA}")
    fake.chmod(0o700)
    return fake


def timer_control(tmp_path):
    session = prepared(tmp_path)
    fake = fake_orca(tmp_path)
    script = session.workspace / ".agents/skills/plot-session/scripts/worker_status.py"
    env = session.env | {"PLOT_SESSION_ORCA": str(fake), "ORCA_TERMINAL_HANDLE": HANDLE}
    # The bot's chat carries its own caller identity, which the timer must not send with.
    env |= {"ORCA_BOT_TOOLS_TOKEN": "chat-token", "ORCA_AGENT_SESSION_ID": "chat-session"}
    owner, workspace = "bot:Lead", Path(env["HOME"]) / ".orca/bots/lead"
    workspace.mkdir(parents=True)
    (workspace / "bot.json").write_text(json.dumps({"id": "bot-fixture", "name": "Lead"}))

    def control(*members):
        args = [sys.executable, str(script), "watch", "--run", owner]
        for host, path, identifier, *nudged in members:
            args.extend(("--member", host, str(path), identifier, str(nudged[0] if nudged else 0)))
        result = subprocess.run(
            args, cwd=workspace, env=env, timeout=15, capture_output=True, text=True
        )
        assert result.returncode == 0, result.stdout + result.stderr
        return json.loads(result.stdout)

    return control, workspace / ".slopmeister-tmp/worker-watch/roster.json"


def write_workers(root, name, stamp):
    workspace = root / name
    workspace.mkdir()
    note = workspace / "worker-NOTES.md"
    note.touch()
    os.utime(note, (stamp, stamp))
    remote = Path("/family/paired-worker")
    data = {"local": [row(workspace, LOCAL)], "linux": [row(remote, REMOTE)]}
    (root / "workers.json").write_text(json.dumps(data))
    return ("local", workspace, LOCAL), ("linux", remote, REMOTE)


def test_healthy_scan_leaves_roster_alone_and_wakes_no_bot(tmp_path):
    """Bug: re-arming an unchanged roster rewrote it, or a healthy worker woke the bot."""
    control, roster = timer_control(tmp_path)
    healthy, _ = write_workers(tmp_path, "worker", int(time.time()))
    reads = tmp_path / "reads"
    try:
        assert control(healthy) == {"watch": "armed", "active": 1}
        wait_for(reads.exists)
        before = roster.stat().st_mtime_ns
        assert control(healthy) == {"watch": "armed", "active": 1}
        assert roster.stat().st_mtime_ns == before
        assert reads.read_text().splitlines() == ["local"]
        assert not (tmp_path / "automations").exists() and not (tmp_path / "mail").exists()
        assert control() == {"watch": "stopped", "active": 0}
    finally:
        control()


def test_bot_owner_timer_wakes_its_chat_through_one_reminder_and_stop_removes_it(tmp_path):
    control, roster = timer_control(tmp_path)
    now = int(time.time())
    local, remote = write_workers(tmp_path, "bot-worker", now - 25 * 60)
    automations, removed = tmp_path / "automations", tmp_path / "removed"
    notice = roster.parent / "due.json"
    try:
        assert control(local, (*remote, (now - 16 * 60) * 1000)) == {"watch": "armed", "active": 2}
        assert roster.parent.stat().st_mode & 0o777 == 0o700
        wait_for(lambda: notice.exists() and automations.exists())
        (created,) = [json.loads(line) for line in automations.read_text().splitlines()]
        argv = created["argv"]
        assert argv[argv.index("--bot") + 1] == "Lead" and "--once" in argv
        assert "due.json" in argv[argv.index("--prompt") + 1]
        assert Path(created["cwd"]).resolve() == roster.parent.parent.parent.resolve()
        assert created["caller"] == ["ORCA_AGENT_SESSION_ID"]
        assert notice.stat().st_mode & 0o777 == 0o600
        # The paired host has no SSH route here, so its activity stays unread and its overdue
        # escalation waits, because the worker may have moved since its nudge.
        assert json.loads(notice.read_text()) == {
            "reminder": "automation-fixture",
            "workers": [
                {
                    "host": "local",
                    "workspace": str(local[1]),
                    "orcaSessionId": LOCAL,
                    "review": "nudge",
                },
            ],
        }
        assert not (tmp_path / "mail").exists()
        assert control() == {"watch": "stopped", "active": 0}
        assert removed.read_text().splitlines() == ["automation-fixture"]
        assert not notice.exists()
    finally:
        control()


def test_one_stalled_worker_wakes_its_bot_twice_until_it_moves(tmp_path, monkeypatch):
    """Bug: an Orca row without its wait between identical reads reopens an escalated stall."""
    fake = fake_orca(tmp_path)
    start = int(time.time())
    local, _ = write_workers(tmp_path, "worker", start - 25 * 60)
    clock = [start * 1000]
    monkeypatch.setattr(status, "now_ms", lambda: clock[0])
    progress, workers = {}, [monitor.Worker("local", str(local[1]), LOCAL, 0, clock[0])]

    def wake(minutes, **fields):
        clock[0] += minutes * monitor.MINUTE
        unclear = fields.pop("unclear", False)
        agent = row(local[1], LOCAL, **fields)
        if unclear:
            agent["agents"][0].pop("agentWait")
        (tmp_path / "workers.json").write_text(json.dumps({"local": [agent]}))
        found, _ = monitor.sample(str(fake), workers, progress)
        # This home has no Context Meter, and a missing count is no stall.
        due = [item for item in found if item["review"] in reminder.STALLS]
        for item in due:
            progress[workers[0].key].record_notice(clock[0], item["review"])
        return [item["review"] for item in due]

    assert wake(0) == ["nudge"]
    workers[0] = monitor.Worker("local", str(local[1]), LOCAL, clock[0], workers[0].since)
    assert wake(15) == ["escalate"]
    assert wake(2, unclear=True) == []
    assert [wake(minutes) for minutes in (2, 15, 15)] == [[], [], []]
    assert wake(2, agentWait={"source": "hook", "since": clock[0]}) == []
    assert wake(2) == []
    assert len(wake(16)) == 1


def test_watch_owner_matches_display_name_with_spaces_ids_and_refuses_ambiguity(
    tmp_path, monkeypatch
):
    """Stall watch accepts spaces/signs and digit/letter IDs, refusing duplicates."""
    import pytest

    from slopmeister.session import worker_status_watch as watch

    bot_dir = tmp_path / ".orca/bots/build-manager"
    bot_dir.mkdir(parents=True)
    digit_id = "8a94d1db-2183-4bd3-abdf-4ff3af615b50"
    letter_id = "ba1d1540-5ad4-4aa4-8c44-f7578e3bb698"
    (bot_dir / "bot.json").write_text(json.dumps({"id": digit_id, "name": "Build | Manager"}))
    bots = [
        {"id": digit_id, "name": "Build | Manager"},
        {"id": letter_id, "name": "Letter Bot"},
        {"id": "dup-1", "name": "Same Name"},
        {"id": "dup-2", "name": "Same Name"},
    ]

    def fake_read(argv):
        if argv[1:3] == ["bot", "list"]:
            return {"ok": True, "result": {"bots": bots}}
        return {"ok": True, "result": {"bot": "Build | Manager", "chats": [{"self": True}]}}

    monkeypatch.setattr(status, "read_json", fake_read)
    assert watch.Owner(str(bot_dir), "chat-1", "bot:Build | Manager").current("orca") is True
    assert watch.Owner(str(bot_dir), "chat-1", f"bot:{digit_id}").current("orca") is True
    assert watch.Owner(str(bot_dir), "chat-1", f"bot:{letter_id}").current("orca") is False
    assert watch.Owner(str(bot_dir), "chat-1", "bot:Same Name").current("orca") is False
    monkeypatch.setenv("HOME", str(tmp_path))
    monkeypatch.setenv(watch.reminder.CHAT, "chat-1")
    monkeypatch.chdir(bot_dir)
    with pytest.raises(status.ReadError) as refused:
        watch.attached_owner("orca", "bot:Same Name", verify=True)
    assert "bot:dup-1" in str(refused.value) and "bot:dup-2" in str(refused.value)
    assert watch.attached_owner("orca", f"bot:{digit_id}", verify=True).run == f"bot:{digit_id}"
