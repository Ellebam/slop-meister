"""Use a private installation. No real manager, automations, workers or board."""

import fcntl
import hashlib
import json
import os
from pathlib import Path
import shutil
import socketserver
import subprocess
import sys
import tempfile
import threading
import time


class Board(socketserver.StreamRequestHandler):
    def handle(self):
        requests.append(json.loads(self.rfile.readline()))
        self.wfile.write(b'{"number":20,"url":"https://example.invalid"}\n')


def worker(*args):
    p = subprocess.run(
        [sys.argv[1], "--json", "worker", *args], cwd=bot, env=env, timeout=12, capture_output=True
    )
    assert p.returncode == 0, (p.stdout, p.stderr)
    return json.loads(p.stdout)["result"]


with tempfile.TemporaryDirectory(dir="/tmp") as tmp:
    home = Path(tmp).resolve()
    bot = home / ".orca/bots/demo"
    bot.mkdir(parents=True)
    (bot / "bot.json").write_text('{"id":"demo"}')
    work = home / "demo"
    work.mkdir()
    notes = work / "demo-NOTES.md"
    # Debug symbols can put a test build over the release reader's 128 MiB limit.
    binary = home / "slop"
    shutil.copyfile(sys.argv[1], binary)
    if binary.stat().st_size > 128 * 1024 * 1024:
        subprocess.run(["strip", "-S", binary], check=True, timeout=30)
    pin = hashlib.sha256(binary.read_bytes()).hexdigest()
    data = home / ".local/share/slop"
    installed = data / "releases" / pin / "slop"
    installed.parent.mkdir(parents=True)
    binary.rename(installed)
    installed.chmod(0o700)
    (data / "current").symlink_to("releases/" + pin)
    session = "00000000-0000-0000-0000-000000000001"
    agent = dict(
        agentType="codex", orcaSessionId=session, hasLivePty=True, state="working", agentWait=None
    )
    record = dict(truncated=False, worktrees=[dict(path=str(work), agents=[agent])])
    env = dict(
        PATH=os.environ["PATH"],
        HOME=str(home),
        TEST_CALLS=str(home / "calls"),
        XDG_STATE_HOME=str(home),
        ORCA_AGENT_SESSION_ID="chat",
        TEST_WORKERS=json.dumps(record),
        PLOT_SESSION_ORCA=str(Path(__file__).with_name("orca").resolve()),
    )
    for reason, waiting in [("review", True), ("none", False)]:
        notes.write_text(f"Context recovery owner: host:local\n- Waiting on: {reason}\n")
        assert worker("activity", str(work))[str(work)]["waiting"] is waiting
    folder = bot / ".slopmeister-tmp/worker-watch"
    path = home / "slopmeister/board/agent.sock"
    path.parent.mkdir(parents=True, mode=0o700)
    requests = []
    with socketserver.UnixStreamServer(str(path), Board) as board:
        threading.Thread(target=board.serve_forever, daemon=True).start()
        try:
            nudged = str(int(time.time() * 1000) - 16 * 60000)
            watch = worker(
                "watch", "--run", "bot:Demo", "--member", "local", str(work), session, nudged
            )
            assert watch == {"watch": "armed", "active": 1}
            for _ in range(120):
                if (folder / "due.json").exists():
                    break
                time.sleep(0.05)
            assert len(requests) == 1 and requests[0]["run"] == "bot:Demo", (
                requests,
                (home / "calls").read_text(),
            )
            due = json.loads((folder / "due.json").read_text())
            assert (
                due["workers"][0]["review"] == "escalate"
                and due["workers"][0]["board"]["number"] == 20
            )
            calls = (home / "calls").read_text()
            assert worker("watch-ensure") == {"watch": "alive", "active": 1}
            assert calls == (home / "calls").read_text()
        finally:
            assert worker("watch", "--run", "bot:Demo")["active"] == 0
            board.shutdown()
        with (folder / "timer-chat").open() as lease:
            for _ in range(70):
                try:
                    fcntl.flock(lease, fcntl.LOCK_EX | fcntl.LOCK_NB)
                    break
                except BlockingIOError:
                    time.sleep(0.05)
            else:
                raise AssertionError("timer still armed")
        assert not (folder / "due.json").exists()
    # A missing worktree alone cannot distinguish harvest from an unavailable host.
    record["worktrees"] = []
    env["TEST_WORKERS"] = json.dumps(record)
    work.rename(home / "retired")
    roster = folder / "roster.json"
    args = ["watch", "--run", "bot:Demo", "--member", "local", str(work), session]
    try:
        stalls = folder / "stalls.json"
        before = stalls.read_bytes()
        worker(*args, "0")
        for _ in range(80):
            if stalls.read_bytes() != before:
                break
            time.sleep(0.05)
        assert stalls.read_bytes() != before
        assert json.loads(roster.read_text())["workers"]
        state = home / ".local/state/slop"
        (state / "launch-refs").mkdir(mode=0o700)
        index = state / "launch-index.json"
        index.write_text('{"version":1,"refs":{}}')
        index.chmod(0o600)
        assert worker("activity", str(work))[str(work)] == {"retired": True}
        worker(*args, "1")
        for _ in range(80):
            if not json.loads(roster.read_text())["workers"]:
                break
            time.sleep(0.05)
        assert not json.loads(roster.read_text())["workers"], "harvest left the worker enrolled"
    finally:
        worker("watch", "--run", "bot:Demo")
