from datetime import UTC, datetime
import json
import os
from pathlib import Path
import uuid

import pytest

from slopmeister.quality import identifiers
from slopmeister.session import launch_identity
from slopmeister.threads.timing import live

BASE = 1_800_000_000
NOW = BASE + 1000
MANAGER = (
    "- Manager and your sole recovery owner: `sample-wave`, host Mac, `run:run_abc123`. More text."
)


def stamp(offset):
    return datetime.fromtimestamp(BASE + offset, UTC).isoformat()


def log(home, workspace, *, tool="codex", closed=False, manager=MANAGER):
    session_id = str(uuid.uuid4())
    kickoff = "Mode: spine\n" + manager
    if tool == "codex":
        root = home / ".codex/sessions/2027/01/01"
        rows = [
            {
                "type": "session_meta",
                "payload": {
                    "id": session_id,
                    "cwd": str(workspace),
                    "originator": "codex-tui",
                },
            }
        ]
        rows += [event(0, "UserMessage", content=[{"text": kickoff}])]
        rows += [event(100, "CommandExecution", command=["sh", "-c", review("plan")])]
        if not closed:
            rows += [event(150, "CommandExecution", command=["sh", "-c", review("plan")])]
        rows += [event(200, "FileChange", changes={"/work/code.py": {"diff": "x"}})]
        if closed:
            rows += [event(400, "CommandExecution", command=["sh", "-c", review("diff")])]
            rows += [
                event(
                    600, "AgentMessage", content=[{"text": "**Result** ready\n**Your move** test"}]
                )
            ]
            rows += [
                {"timestamp": stamp(600), "type": "event_msg", "payload": {"type": "task_complete"}}
            ]
        else:
            rows += [
                {"timestamp": stamp(900), "type": "event_msg", "payload": {"type": "token_count"}}
            ]
    else:
        root = home / ".claude/projects/sample"
        rows = [
            {
                "sessionId": session_id,
                "cwd": str(workspace),
                "type": "user",
                "timestamp": stamp(0),
                "message": {"content": kickoff},
            }
        ]
    root.mkdir(parents=True, exist_ok=True)
    path = root / f"{session_id}.jsonl"
    path.write_text("".join(json.dumps(r) + "\n" for r in rows))
    os.utime(path, (NOW, NOW))
    return session_id, path


def review(mode):
    return f"bin/slopmeister review review --mode {mode} --cwd ."


def event(offset, kind, **values):
    return {
        "timestamp": stamp(offset),
        "type": "event_msg",
        "payload": {
            "type": "item_completed",
            "item": {"type": kind, **values},
        },
    }


@pytest.fixture
def setup_live(tmp_path, monkeypatch):
    monkeypatch.setattr(Path, "home", lambda: tmp_path)
    monkeypatch.setattr(live.paths, "ROOT", tmp_path / "repository")
    monkeypatch.setenv("CODEX_HOME", str(tmp_path / ".codex"))
    monkeypatch.setenv("CODEX_THREAD_ID", str(uuid.uuid4()))
    monkeypatch.setattr(live.time, "time", lambda: NOW)
    patterns = tmp_path / "private-patterns"
    patterns.write_text("privateco\n")
    patterns.chmod(0o600)
    monkeypatch.setenv(identifiers.PATTERN_VARIABLE, str(patterns))
    monkeypatch.setenv("SLOPMEISTER_GITHUB_OWNER", "ourco")
    plots = tmp_path / "plots/sample"
    plots.mkdir(parents=True)
    (plots / "plot.toml").write_text("")
    monkeypatch.setenv("PLOT_DECLARATIONS", str(plots.parent))
    workspace = tmp_path / "sample-1-task"
    workspace.mkdir()
    session_id, path = log(tmp_path, workspace)
    launch_identity.write(workspace, (workspace.name, "codex", session_id))
    entry = {"handle": "term_one", "agentIdentity": "codex", "worktreePath": str(workspace)}
    monkeypatch.setattr(live, "inventory", lambda: [entry])
    return tmp_path, workspace, path
