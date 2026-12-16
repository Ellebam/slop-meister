"""Check the home chat threshold, reset history and newest workspace-bound agy log."""

import json
import os
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile

sys.path.insert(0, str(Path.cwd()))
from slopmeister.session import context_meter


def decide(expected, count, clear=True):
    args = [sys.argv[1], "--json", "redispatch", "bot"]
    if clear:
        args.append("--questions-clear")
    p = subprocess.run(args, cwd=bot, env=env, capture_output=True, timeout=10)
    data = json.loads(p.stdout)["result"]
    assert data == dict(action=expected, compactions=count), data


os.umask(0o077)
with tempfile.TemporaryDirectory() as tmp:
    home = Path(tmp).resolve()
    bot = home / ".orca/bots/demo"
    (bot / ".slopmeister-tmp").mkdir(parents=True)
    (bot / "bot.json").write_text('{"id":"demo"}')
    session = "00000000-0000-4000-8000-000000000001"
    calls = home / "calls"
    env = dict(
        PATH=os.environ["PATH"],
        HOME=str(home),
        ORCA_AGENT_SESSION_ID="chat",
        TEST_CALLS=str(calls),
        CLAUDE_CODE_SESSION_ID=session,
        TEST_RUNS="[]",
        PLOT_SESSION_ORCA=str(Path(__file__).with_name("orca").resolve()),
    )
    log = home / ".claude/projects/demo" / f"{session}.jsonl"
    log.parent.mkdir(parents=True)
    usage = dict(
        input_tokens=42, output_tokens=1, cache_creation_input_tokens=0, cache_read_input_tokens=0
    )
    row = dict(
        type="assistant",
        cwd=str(bot),
        sessionId=session,
        message=dict(model="sample", id="sample", usage=usage),
    )
    compact = (
        '{"type":"system","subtype":"compact_boundary",'
        '"compactMetadata":{"preTokens":100,"postTokens":43}}\n'
    )
    log.write_text(compact * 20 + json.dumps(row) + "\n")
    decide("continue", 20)
    log.write_text(compact * 21 + json.dumps(row) + "\n")
    decide("protected", 21, False)
    for previous in [dict(status="running"), dict(status="completed", chatSessionId="chat")]:
        env["TEST_RUNS"] = json.dumps([previous])
        decide("already-reset", 21)
    env["TEST_RUNS"] = json.dumps([dict(status="completed", chatSessionId="other")])
    decide("reset", 21)

    env["TEST_CLIENT"] = "antigravity"
    root = home / ".gemini/antigravity-cli"
    root.mkdir(parents=True)
    db = sqlite3.connect(root / "conversation_summaries.db")
    db.execute(
        "CREATE TABLE conversation_summaries(conversation_id TEXT PRIMARY KEY,"
        "parent_conversation_id TEXT,workspace_uris TEXT,last_modified_time TEXT)"
    )
    for day, n in [(2, 1), (1, 25)]:
        key = session[:-1] + str(day)
        db.execute(
            "INSERT INTO conversation_summaries VALUES (?,?,?,?)",
            (key, "", json.dumps([bot.as_uri()]), f"2026-01-0{day}"),
        )
        log = root / "brain" / key / ".system_generated/logs/transcript.jsonl"
        log.parent.mkdir(parents=True)
        event = dict(
            type="CHECKPOINT",
            source="SYSTEM",
            status="DONE",
            content="# Resuming from a compaction",
        )
        log.write_text(
            (json.dumps(event) + "\n") * n + json.dumps(dict(event, status="RUNNING")) + "\n"
        )
    db.commit()
    db.close()
    newest = context_meter.agy_bound(root, str(bot))[-1]
    expected = context_meter.agy_count(root, bot, newest)
    assert expected == 1
    decide("continue", expected)
    runs = [json.loads(line)["args"] for line in calls.read_text().splitlines()]
    assert sum(args[:2] == ["automations", "run"] for args in runs) == 1
