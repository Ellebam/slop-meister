"""Replay a recorded sequence of Codex session events and Orca observations in both readers."""

import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time

sys.path.insert(0, str(Path.cwd()))
from slopmeister.session import context_redispatch as py


def invoke(*args):
    env["TEST_WORKERS"] = json.dumps(status)
    p = subprocess.run([sys.argv[1], "--json", *args], capture_output=True, env=env, timeout=10)
    obj = json.loads(p.stdout)
    assert obj.get("result") is not None, obj
    return obj["result"]


with tempfile.TemporaryDirectory() as root:
    home = Path(root).resolve()
    ws = home / "demo"
    ws.mkdir()
    session = "00000000-0000-0000-0000-000000000001"
    owner = "host:local"
    env = dict(
        PATH=os.environ["PATH"],
        HOME=str(home),
        TEST_CALLS=str(home / "calls"),
        PLOT_SESSION_ORCA=str(Path(__file__).with_name("orca").resolve()),
    )
    folder = home / ".local/state/slop/launch"
    folder.mkdir(mode=0o700, parents=True)
    identity = folder / (hashlib.sha256(str(ws).encode()).hexdigest() + ".json")
    identity.write_text(
        json.dumps(
            dict(
                workspace=str(ws),
                task="demo",
                version=1,
                state="confirmed",
                tool="codex",
                session_id=session,
            )
        )
    )
    identity.chmod(0o600)
    log = home / ".codex/sessions" / f"rollout-demo-{session}.jsonl"
    log.parent.mkdir(parents=True)
    notes = ws / "demo-NOTES.md"
    agent = dict(
        state="done",
        agentWait=None,
        agentType="codex",
        hasLivePty=True,
        orcaSessionId="live",
        updatedAt=10,
    )
    status = dict(truncated=False, worktrees=[dict(path=str(ws), hostId="local", agents=[agent])])
    common = ["--workspace", str(ws), "--questions-clear", "--windows-clear"]
    verify = [
        "redispatch",
        "verify",
        *common,
        "--handoff-checked",
        "--tool",
        "codex",
        "--session-id",
        session,
        "--owner-run",
        owner,
        "--self-run",
        owner,
        "--orca-session",
        "live",
    ]
    request = py.Request(str(ws), "codex", session, owner, owner, True, True, True, "live")
    data = [
        dict(type="session_meta", payload=dict(id=session, cwd=str(ws))),
        dict(type="turn_context", payload=dict(model="sample")),
    ]
    for count in (0, 2, 3, 4):
        usage = dict(
            type="event_msg",
            payload=dict(
                type="token_count",
                info=dict(
                    model_context_window=1000,
                    last_token_usage=dict(input_tokens=42, output_tokens=1, total_tokens=43),
                ),
            ),
        )
        log.write_text(
            "".join(json.dumps(r) + "\n" for r in data + [dict(type="compacted")] * count + [usage])
        )
        row = dict(
            client="codex",
            sessionId=session,
            workspace="demo",
            model="sample",
            context=dict(current=43, peak=43, window=1000),
            compactions=dict(count=count),
        )
        meter = dict(
            schema=1, available=True, complete=True, live=True, malformed=0, sessions=[row]
        )
        inspect = invoke("redispatch", "inspect", *common)
        assert (
            inspect["action"] == py.worker_action(count, False, True, True)
            and inspect["compactions"] == count
        ), inspect
        for wait in (None, {"kind": "approval"}):
            agent["agentWait"] = wait
            expected = py.verify(meter, dict(ok=True, result=status), request)
            assert invoke(*verify)["action"] == expected, expected
    notes.write_text(f"Context redispatch request: {session}\nContext recovery owner: host:local\n")
    assert invoke("redispatch", "inspect", *common)["action"] == "already-requested"
    agent["agentWait"] = None
    status["worktrees"][0]["agents"].append(dict(agent, hasLivePty=False, updatedAt=11))
    assert invoke(*verify)["action"] == "unknown-agent"
    assert invoke("meter", "run", "--dry-run")["actions"][0]["reason"] == "session-state"
    assert not (folder.parent / "host-meter-handled.json").exists()
    # The launch double accepts only the confirmed local directory worker, once.
    status["worktrees"][0]["agents"].pop()
    fake = b"""#!/usr/bin/env python3
from pathlib import Path
import json,sys
assert sys.argv[1:]==["--json","launch","--directory","demo","demo","--redispatch","--tool","codex"]
kickoff = sys.stdin.read()
assert kickoff.startswith("Mode: spine") and "Dispatcher: bot:Dispatcher" in kickoff.splitlines()
with (Path.home()/"launches").open("a") as out:
    print("launch",file=out)
print(json.dumps({"ok":True,"result":{"workspace":str(Path.home()/"demo"),"confirmed":True}}))
"""
    digest = hashlib.sha256(fake).hexdigest()
    exe = home / ".local/share/slop/releases" / digest / "slop"
    exe.parent.mkdir(parents=True)
    exe.write_bytes(fake)
    exe.chmod(0o700)
    other = b"#!/bin/sh\nexit 1\n"
    latest = exe.parent.parent / hashlib.sha256(other).hexdigest()
    latest.mkdir()
    (latest / "slop").write_bytes(other)
    (latest / "slop").chmod(0o700)
    (latest.parent.parent / "current").symlink_to("releases/" + latest.name)
    folder.parent.chmod(0o700)
    config = ws / ".slopmeister-config"
    config.mkdir(mode=0o700)
    roots = [
        ".agents",
        ".claude",
        ".codex",
        ".mcp.json",
        "AGENTS.md",
        "AGENTS.override.md",
        "CLAUDE.local.md",
        "CLAUDE.md",
    ]
    for sub in [".claude/skills", ".claude/agents", ".claude/commands", ".agents/skills"]:
        (ws / sub).mkdir(parents=True)
    files = {
        str(p.relative_to(ws)): [None, p.stat().st_mode & 0o7777]
        for root in roots
        for p in [ws / root, *(ws / root).glob("**/*")]
        if p.exists()
    }
    (config / "spine.lock.toml").write_text("")
    saved = dict(
        version=3,
        plot="demo",
        worktree=str(ws),
        task="demo",
        run="worker",
        tool="codex",
        roots=roots,
        grants=[],
        commit="-",
        shipping="deny",
        release=digest,
        files=files,
        directory=True,
        spine_digest=hashlib.sha256(b"").hexdigest(),
    )
    state = config / "state.json"
    state.write_text(json.dumps(saved))
    state.chmod(0o600)
    records = home / "installed/tmp/plot-session"
    records.mkdir(mode=0o700, parents=True)
    (home / ".slopmeister").mkdir()
    (home / ".slopmeister/checkout").symlink_to(home / "installed")
    for name, value in [
        ("demo.md", "Mode: spine\n"),
        ("demo.run", "run_abcdef"),
        ("demo.orca", "term_demo"),
    ]:
        (records / name).write_text(value)
        (records / name).chmod(0o600)

    def sweep(dry=False):
        return invoke("meter", "run", *(["--dry-run"] if dry else []))["actions"][0]

    assert sweep(True)["action"] == "would-redispatch"
    (records / "demo.orca").write_text("term_other")
    assert sweep()["action"] == "unconfirmed-run"
    (records / "demo.orca").write_text("term_demo")
    roster = folder.parent / "roster.json"
    roster.write_text(json.dumps(dict(drained=digest, plots={}, active={})))
    roster.chmod(0o600)
    held = sweep(True)
    assert held["action"] == "owner-held", held
    assert not (folder.parent / "roster.lock").exists()
    assert sweep()["action"] == "owner-held"
    roster.unlink()
    env["TEST_RUN"] = "run_123456"
    stale = sweep()
    assert stale["action"] == "unconfirmed-run", stale
    del env["TEST_RUN"]
    assert not (folder.parent / "host-meter-handled.json").exists()
    assert not (home / "launches").exists()
    ready = notes.read_text()
    for flag in ["Board question open: 1", "Window open: demo"]:
        notes.write_text(ready + flag + "\n")
        assert sweep()["reason"] == "open-question-or-window"
    notes.write_text(ready.replace(owner, "bot:Other"))
    assert sweep()["reason"] == "other-owner"
    notes.write_text(ready)
    import sqlite3

    store = home / ".local/state/slopmeister/board/board.sqlite3"
    store.parent.mkdir(parents=True)
    db = sqlite3.connect(store)
    db.execute("CREATE TABLE question (run TEXT, environment TEXT)")
    db.execute("INSERT INTO question VALUES ('run_abcdef','')")
    db.commit()
    assert sweep()["action"] == "question-not-clear"
    db.execute("DELETE FROM question")
    db.commit()
    db.close()
    assert sweep()["action"] == "redispatched"
    assert sweep()["reason"] == "already-handled"
    assert (home / "launches").read_text() == "launch\n"

    # A host recovery changes the Orca session without running inside the manager chat.
    bot = home / ".orca/bots/demo"
    watch = bot / ".slopmeister-tmp/worker-watch"
    watch.mkdir(mode=0o700, parents=True)
    (bot / "bot.json").write_text('{"id":"demo"}')
    roster = watch / "roster.json"
    manager = dict(workspace=str(bot), handle="chat", run="bot:Demo")
    member = dict(workspace=str(ws), host="local", session=session, since=10, nudged=10)
    agent["orcaSessionId"] = session[:-1] + "2"
    env.update(ORCA_AGENT_SESSION_ID="chat", TEST_WORKERS=json.dumps(status))
    for route in ["bot:Other", "bot:Demo"]:
        saved["manager_run"] = route
        state.write_text(json.dumps(saved))
        roster.write_text(json.dumps(dict(owner=manager, workers=[member])))
        roster.chmod(0o600)
        stalls = watch / "stalls.json"
        stalls.unlink(missing_ok=True)
        timer = subprocess.Popen([sys.argv[1], "worker", "timer"], cwd=bot, env=env)
        try:
            for _ in range(120):
                current = json.loads(roster.read_text())["workers"][0]
                if current != member or stalls.exists():
                    break
                time.sleep(0.05)
            else:
                raise AssertionError("no watch decision")
            if route == "bot:Demo":
                assert current["session"] == agent["orcaSessionId"] and current["nudged"] == 0, (
                    current
                )
            else:
                assert current == member
        finally:
            subprocess.run(
                [sys.argv[1], "worker", "watch", "--run", "bot:Demo"], cwd=bot, env=env, check=True
            )
            assert timer.wait(timeout=6) == 0
