"""Read the existing local session inventory without touching agent state."""

import hashlib
import json
import os
from pathlib import Path
import re
import sqlite3
import sys
import time
import uuid

from slopmeister import paths
from slopmeister.errors import SlopmeisterError
from slopmeister.launch import terminal
from slopmeister.quality import identifiers
from slopmeister.session import context_meter, launch_identity
from slopmeister.session.service_actions.process import Run, invoke
from slopmeister.threads.timing import agy, claude, codex, history, progress, queued
from slopmeister.threads.timing.events import Session
from slopmeister.threads.timing.stages import RANK

TIMEOUT = 15
NAME = re.compile(r"[a-zA-Z0-9][a-zA-Z0-9_.:-]{0,127}")
# Orca names agy "antigravity". Each value is the tool a launcher identity records.
AGENTS = {"claude": "claude", "codex": "codex", "antigravity": "agy"}


def _local(*args: str) -> dict:
    env = os.environ.copy()
    for key in ("ORCA_ENVIRONMENT", "ORCA_PAIRING_CODE"):
        env.pop(key, None)
    return json.loads(invoke(Run([terminal.binary(), *args, "--json"], env, timeout=TIMEOUT)))


def inventory() -> list[dict]:
    envelope = _local("terminal", "list")
    data = envelope.get("result", {})
    if envelope.get("ok") is not True or data.get("truncated") is not False:
        raise SlopmeisterError("local session inventory incomplete")
    if not isinstance(data.get("terminals"), list):
        raise SlopmeisterError("local session inventory invalid")
    return [entry for entry in data["terminals"] if _running(entry)]


def _running(entry: dict) -> bool:
    if not isinstance(entry, dict):
        raise ValueError("invalid terminal")
    return (
        (entry.get("agentIdentity") in AGENTS or _launched(entry))
        and entry.get("executionHostId") == "local"
        and entry.get("connected") is not False
        and entry.get("orphaned") is not True
    )


def bot_listing() -> dict | None:
    """This host's bots, None when Orca cannot list them."""
    try:
        envelope = _local("bot", "list", "--environment", "local")
    except SlopmeisterError, OSError, ValueError, TypeError, RecursionError:
        return None
    if not isinstance(envelope, dict) or envelope.get("ok") is not True:
        return None
    result = envelope.get("result")
    return result if isinstance(result, dict) else None


def _launched(entry: dict) -> bool:
    """Orca can report no agent for a live agent, so a launched workspace still counts."""
    location = entry.get("worktreePath")
    if entry.get("agentIdentity") is not None or not isinstance(location, str) or not location:
        return False
    try:
        return launch_identity.path(Path(location)).exists()
    except OSError, RuntimeError:
        return False


def _launched_tool(workspace: Path) -> str | None:
    """The identity's tool, only where that identity also confirms the session."""
    for tool in AGENTS.values():
        try:
            _identity(workspace, tool)
        except OSError, ValueError, KeyError, TypeError:
            continue
        return tool
    return None


def _identity(workspace: Path, tool: str) -> dict:
    source = launch_identity.path(workspace)
    if source.stat().st_size > 8192:
        raise ValueError("invalid launcher identity")
    value = launch_identity.private_json(source, "launcher identity")
    valid = (
        value.get("version") == 1
        and value.get("state") == "confirmed"
        and value.get("workspace") == str(workspace)
        and value.get("task") == workspace.name
        and value.get("tool") == tool
        and launch_identity.TASK.fullmatch(workspace.name)
        and str(uuid.UUID(value["session_id"])) == value["session_id"]
    )
    if not valid:
        raise ValueError("unconfirmed session")
    return value


def _session(workspace: Path, tool: str) -> Session:
    identity = _identity(workspace, tool)
    session_id = identity["session_id"]
    if tool == "agy":
        store = Path.home() / context_meter.AGY_STORE
        if session_id not in context_meter.agy_bound(store, str(workspace)):
            raise ValueError("native identity mismatch")
        path = store / "brain" / session_id / context_meter.FULL_TRANSCRIPT
        return agy.read(str(path), str(workspace), time.time(), strict=True)
    if tool == "codex":
        matches = list(paths.codex_home().glob(f"sessions/**/*{session_id}.jsonl"))
    else:
        matches = list((Path.home() / ".claude/projects").glob(f"*/{session_id}.jsonl"))
    if len(matches) != 1:
        raise ValueError("native record unavailable")
    path = matches[0]
    session = (
        codex.read(str(path), strict=True, starts=True)[0]
        if tool == "codex"
        else claude.read(str(path), time.time(), strict=True)
    )
    if session.session_id != session_id or Path(session.cwd).resolve() != workspace:
        raise ValueError("native identity mismatch")
    return session


def _label(value: str | None, pattern: re.Pattern | None) -> str | None:
    if not isinstance(value, str) or pattern is None or not NAME.fullmatch(value):
        return None
    return None if pattern.search(value) else value


def _row(entry: dict, host: str, plots: set[str], now: float) -> tuple[dict, Session | None, str]:
    location = entry.get("worktreePath")
    try:
        workspace = Path(location).resolve() if isinstance(location, str) else None
    except OSError, RuntimeError:
        workspace = None
    agent = entry.get("agentIdentity")
    tool = AGENTS.get(agent) or (_launched_tool(workspace) if workspace else None)
    # One workspace and tool is one row, whatever terminals are open in it.
    handle = str(entry.get("handle"))
    identity = str(workspace) + str(tool) if workspace else handle + str(agent) + handle
    result = {
        "session": hashlib.sha256(identity.encode()).hexdigest()[:20],
        "name": workspace.name if workspace else None,
        "host": host,
        "plot": history.plot_for(str(workspace), plots) if workspace else None,
        "tool": tool,
        "manager_host": None,
        "manager": None,
        "state": "unknown",
        "stage": None,
        "step_started_at": None,
        "step_seconds": None,
        "started_at": None,
        "total_seconds": None,
        "extra_rounds": None,
        "expected_finish_at": None,
        "estimate_sessions": None,
        "step_usual_seconds": None,
        "step_usual_sessions": None,
        "observed_at": round(now),
        "last_activity_at": None,
        "ticket": queued.live_ticket(workspace) if workspace else None,
    }
    try:
        session = _session(workspace, tool) if workspace and tool else None
        if session and session.mode == "spine" and session.activity:
            result.update(progress.timings(session, now))
            if session.manager:
                result["manager_host"], result["manager"] = session.manager
        return result, session, str(workspace) if workspace else ""
    except OSError, ValueError, KeyError, TypeError, AttributeError, sqlite3.Error:
        return result, None, str(workspace) if workspace else ""


def label_pattern() -> re.Pattern[str] | None:
    try:
        return identifiers._pattern(paths.ROOT)
    except SlopmeisterError:
        return None


def rows(host: str, with_queue: bool = False) -> list[dict]:
    pattern = label_pattern()
    now = time.time()
    try:
        plots = {p.parent.name for p in paths.plot_declarations().glob("*/plot.toml")}
        pairs = _distinct([_row(entry, host, plots, now) for entry in inventory()])
        declared = queued.declarations(Path.home(), plots, bot_listing()) if with_queue else []
        if declared is None:
            print("bot list unavailable, no queued rows", file=sys.stderr)
        needed = {row["plot"] for row, _, _ in pairs if row["plot"]}
        needed |= {entry[3] for item in declared or [] for entry in item.entries or ()}
        earlier, complete = (
            history.scan(Path.home(), needed, now, declared=plots) if needed else ([], True)
        )
        active = {cwd for _, _, cwd in pairs if cwd}
        tickets = {row["ticket"] for row, _, _ in pairs if row["ticket"]}
        context: dict[str, object] = {"host": host, "now": now, "history": earlier}
        context |= {"complete": complete, "active": active, "tickets": tickets, "pattern": pattern}
        waiting = queued.rows(declared or [], context)
        return _finish(pairs, earlier, active, pattern, complete) + waiting
    except OSError, ValueError, TypeError, AttributeError:
        raise SlopmeisterError("local session inventory unavailable") from None


def _distinct(pairs: list) -> list:
    """A shell tab beside a worker repeats its workspace's row. A terminal without a workspace
    keeps its own row, since nothing shows that it shares one."""
    tooled = {cwd for row, _, cwd in pairs if cwd and row["tool"]}
    kept, seen = [], set()
    for row, session, cwd in pairs:
        if cwd and ((cwd, row["tool"]) in seen or (not row["tool"] and cwd in tooled)):
            continue
        seen.add((cwd, row["tool"]))
        kept.append((row, session, cwd))
    return kept


def _finish(pairs: list, earlier: list, active: set[str], pattern, complete: bool) -> list[dict]:
    rows = []
    for row, session, _ in pairs:
        if session and row["state"] == "known":
            _enrich(row, session, earlier, active)
            # History read newest first still estimates from what it read before the bound.
            early = RANK[row["stage"]] < RANK["accept"]
            if not complete and early and not row["estimate_sessions"]:
                row.update(state="unknown", estimate_sessions=None, expected_finish_at=None)
                row.update(step_usual_seconds=None, step_usual_sessions=None)
        for key in ("name", "host", "plot", "manager_host", "manager"):
            row[key] = _label(row[key], pattern)
        row["ticket"] = queued.public(row["ticket"], pattern)
        rows.append(row)
    return sorted(
        rows, key=lambda row: (row["manager_host"] or "", row["manager"] or "", row["session"])
    )


def _enrich(row: dict, session: Session, earlier: list[Session], active: set[str]) -> None:
    same = [s for s in earlier if (s.cwd, s.tool) == (session.cwd, session.tool)]
    if same:
        combined = (
            history.merge(same)
            if same[0].session_id == session.session_id
            else history.merge([*same, session])
        )
        # History omits live call starts. Retain them from the confirmed current record.
        combined.command_starts = session.command_starts
        row.update(progress.timings(combined, row["observed_at"]))
    if not session.manager:
        # A redispatch, also to the other tool, keeps the manager of the workspace's first kickoff.
        workspace = sorted(
            (
                s
                for s in earlier
                if s.cwd == session.cwd and s.manager and min(s.activity) < min(session.activity)
            ),
            key=lambda s: max(s.activity),
        )
        if workspace and (manager := workspace[-1].manager):
            row["manager_host"], row["manager"] = manager
    progress.estimate(row, earlier, active)
