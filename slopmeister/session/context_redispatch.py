"""Read context recovery eligibility without sending mail or starting a worker."""

import argparse
from dataclasses import dataclass
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import time
from typing import Any

from slopmeister.session import launch_identity, process_tree

COMPACTIONS = 3
MAX_LINE_BYTES = 64 * 1024 * 1024
TIMEOUT = 30
# A worker mails its request from inside its turn, so the owner waits for that turn to end.
TURN_WAIT = 300
TURN_POLL = 5
ROUTE = re.compile(r"run:run_[a-zA-Z0-9_-]+")
BOT = re.compile(r"bot:[A-Za-z][A-Za-z0-9_-]{0,63}")
MARKER = "Context redispatch request: "


class ObservationError(ValueError):
    """A static diagnostic safe to report without external exception data."""


def worker_action(count: int | None, sent: bool, questions: bool, windows: bool) -> str:
    if count is None:
        return "unknown"
    if count < COMPACTIONS:
        return "continue"
    if sent:
        return "already-requested"
    return "request" if windows and questions else "protected"


def _native_record(record: dict, identity: dict) -> tuple[bool, bool]:
    if identity["tool"] == "codex":
        payload = record.get("payload", {})
        named = record.get("type") == "session_meta"
        valid = (
            payload.get("id") == identity["session_id"]
            and payload.get("cwd") == identity["workspace"]
        )
        if named and not valid:
            raise ObservationError("native identity mismatch")
        return named, record.get("type") == "compacted"
    if record.get("isSidechain"):
        return False, False
    named = (
        record.get("sessionId") == identity["session_id"]
        and record.get("cwd") == identity["workspace"]
    )
    if record.get("sessionId", identity["session_id"]) != identity["session_id"]:
        raise ObservationError("native identity mismatch")
    return named, record.get("type") == "system" and record.get("subtype") == "compact_boundary"


def compactions(path: Path, identity: dict) -> int:
    count, named = 0, False
    deadline = time.monotonic() + TIMEOUT
    with os.fdopen(launch_identity.open_nofollow(path), "rb") as stream:
        info = os.fstat(stream.fileno())
        if not launch_identity.regular_file(info, owned=True):
            raise ObservationError("native log is not an owned regular file")
        # Native logs grow across compactions, so bound time and each read, not total size.
        while line := stream.readline(MAX_LINE_BYTES + 1):
            if time.monotonic() > deadline:
                raise ObservationError("native log read timed out")
            if len(line) > MAX_LINE_BYTES:
                raise ObservationError("native record exceeds size limit")
            try:
                record = json.loads(line)
            except ValueError as error:
                raise ObservationError("unknown native record") from error
            if not isinstance(record, dict):
                raise ObservationError("unknown native record")
            seen, compacted = _native_record(record, identity)
            named = named or seen
            count += int(compacted)
    if not named:
        raise ObservationError("native identity mismatch")
    return count


def _log(identity: dict) -> Path:
    session = identity["session_id"]
    if identity["tool"] == "codex":
        root = Path(os.environ.get("CODEX_HOME", Path.home() / ".codex"))
        matches = list((root / "sessions").rglob(f"*{session}.jsonl"))
    elif identity["tool"] == "claude":
        root = Path(os.environ.get("CLAUDE_CONFIG_DIR", Path.home() / ".claude"))
        matches = list((root / "projects").glob(f"*/{session}.jsonl"))
    else:
        raise ObservationError("unsupported native tool")
    if len(matches) != 1:
        raise ObservationError("unknown native log")
    return matches[0]


def _sent(workspace: Path, session: str) -> bool:
    notes = workspace / f"{workspace.name}-NOTES.md"
    if not notes.exists() and not notes.is_symlink():
        return False
    with os.fdopen(launch_identity.open_nofollow(notes), "rb") as stream:
        if not launch_identity.regular_file(os.fstat(stream.fileno()), owned=True):
            raise ObservationError("unknown task notes")
        # Restart essentials, including this marker, belong in the first 8 KB.
        return (MARKER + session).encode() in stream.read(8192)


def inspect(workspace: Path, *, questions_clear: bool, windows_clear: bool) -> dict:
    identity = launch_identity.read(workspace)
    count = compactions(_log(identity), identity)
    sent = _sent(workspace, identity["session_id"])
    return {
        "task": identity["task"],
        "tool": identity["tool"],
        "session_id": identity["session_id"],
        "compactions": count,
        "action": worker_action(count, sent, questions_clear, windows_clear),
    }


@dataclass(frozen=True)
class Request:
    workspace: str
    tool: str
    session_id: str
    owner: str
    receiver: str
    handoff: bool
    questions_clear: bool
    windows_clear: bool
    orca_session: str = ""


def _integer(value: Any) -> bool:
    return type(value) is int and value >= 0


def _meter(meter: dict, request: Request) -> str | None:
    known = (
        _integer(meter.get("schema"))
        and meter.get("schema") == 1
        and meter.get("available") is True
        and meter.get("complete") is True
        and meter.get("live") is True
        and _integer(meter.get("malformed"))
        and meter.get("malformed") == 0
    )
    if not known or not isinstance(meter.get("sessions"), list):
        return "unavailable-meter"
    rows = [
        s
        for s in meter["sessions"]
        if isinstance(s, dict)
        and s.get("sessionId") == request.session_id
        and s.get("client") == request.tool
        and s.get("workspace") == Path(request.workspace).name
    ]
    if len(rows) != 1:
        return "unknown-session"
    row = rows[0]
    figures = row.get("context", {})
    compaction = row.get("compactions", {})
    count = compaction.get("count") if isinstance(compaction, dict) else None
    valid = (
        isinstance(figures, dict)
        and all(_integer(figures.get(k)) for k in ("current", "peak", "window"))
        and figures.get("window", 0) > 0
        and figures["peak"] >= figures["current"]
        and _integer(count)
        and isinstance(row.get("model"), str)
        and bool(row["model"].strip())
    )
    if not valid:
        return "unknown-figures"
    return "below-threshold" if count < COMPACTIONS else None


def _wait(status: dict, request: Request) -> str | None:
    result = status.get("result", {})
    if (
        status.get("ok") is not True
        or not isinstance(result, dict)
        or result.get("truncated") is not False
        or not isinstance(result.get("worktrees"), list)
    ):
        return "unavailable-host"
    rows = [
        w for w in result["worktrees"] if isinstance(w, dict) and w.get("path") == request.workspace
    ]
    groups = [w.get("agents") for w in rows]
    agents = [agent for group in groups if isinstance(group, list) for agent in group]
    if (
        not all(isinstance(group, list) for group in groups)
        or len(agents) != 1
        or not isinstance(agents[0], dict)
    ):
        return "unknown-agent"
    agent = agents[0]
    if agent.get("agentType") != request.tool or agent.get("state") != "done":
        return "turn-not-ended"
    return "wait-not-clear" if "agentWait" not in agent or agent["agentWait"] is not None else None


def _authority(request: Request) -> str | None:
    # A bot has no Run, so its bot address is its route as recovery owner.
    if not (ROUTE.fullmatch(request.owner) or BOT.fullmatch(request.owner)):
        return "unknown-route"
    # Only the recovery owner acts, so a request that reached anyone else is never passed on.
    if request.receiver != request.owner:
        return "wrong-recovery-owner"
    checks = (
        (request.handoff, "handoff-not-verified"),
        (request.questions_clear, "question-not-clear"),
        (request.windows_clear, "window-not-clear"),
    )
    return next((reason for passed, reason in checks if not passed), None)


def verify(meter: dict, status: dict, request: Request) -> str:
    failure = _authority(request) or _meter(meter, request) or _wait(status, request)
    return failure or "redispatch"


def settle(meter: dict, status: dict, read_status, request: Request) -> str:
    """Verify, rereading Orca while only the sender's turn is still running, within a bound."""
    deadline = time.monotonic() + TURN_WAIT
    while (action := verify(meter, status, request)) == "turn-not-ended":
        if time.monotonic() + TURN_POLL > deadline:
            break
        time.sleep(TURN_POLL)
        status = read_status()
    return action


def _identity(status: dict, request: Request) -> str | None:
    """The ended turn must belong to the worker the roster names, in a live terminal here."""
    rows = [
        w
        for w in status["result"]["worktrees"]
        if isinstance(w, dict) and w.get("path") == request.workspace
    ]
    agent = next(a for w in rows for a in w["agents"])
    named = (
        all(w.get("hostId") == "local" for w in rows)
        and agent.get("hasLivePty") is True
        and bool(request.orca_session)
        and agent.get("orcaSessionId") == request.orca_session
    )
    return None if named else "unknown-agent"


def stall(status: dict, request: Request) -> str:
    failure = (
        _authority(request)
        or _wait(status, request)
        or _identity(status, request)
        or process_tree.commands(request.tool, request.workspace)
    )
    return failure or "restart"


def _json_command(argv: list[str]) -> dict:
    data = json.loads(process_tree.capture(argv))
    if not isinstance(data, dict):
        raise ObservationError("unknown observation")
    return data


def _status(host: str | None) -> dict:
    orca = "/Applications/Orca.app/Contents/Resources/bin/orca"
    return _json_command(
        [
            orca,
            "worktree",
            "ps",
            "--json",
            "--agent-wait",
            *(["--environment", host] if host else []),
        ]
    )


def observe(host: str | None) -> tuple[dict, dict]:
    if sys.platform != "darwin":
        raise ObservationError("Context Meter verification runs on the Mac")
    if host is not None and not re.fullmatch(r"[a-zA-Z0-9][a-zA-Z0-9._-]*", host):
        raise ObservationError("unknown host")
    plugins = Path.home() / "Library/Application Support/orca/plugins/ellebam.context-meter"
    readers = list(plugins.glob("*/src/reader.mjs"))
    if not readers:
        raise ObservationError("Context Meter unavailable")
    reader = max(readers, key=lambda p: p.stat().st_mtime)
    meter = _json_command(
        ["node", str(reader), "--json", "--live", *(["--host", host] if host else [])]
    )
    return meter, _status(host)


def _parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mode", choices=("inspect", "verify", "stall"))
    parser.add_argument("--workspace", type=Path, default=Path.cwd())
    parser.add_argument("--questions-clear", action="store_true")
    parser.add_argument("--windows-clear", action="store_true")
    parser.add_argument("--handoff-checked", action="store_true")
    for name in ("tool", "session-id", "orca-session", "owner-run", "self-run", "host"):
        parser.add_argument("--" + name)
    return parser


def _decide(args: argparse.Namespace) -> dict:
    if args.mode == "inspect":
        return inspect(
            args.workspace.resolve(),
            questions_clear=args.questions_clear,
            windows_clear=args.windows_clear,
        )
    request = Request(
        str(args.workspace if args.host else args.workspace.resolve()),
        args.tool,
        args.session_id,
        args.owner_run or "",
        args.self_run or "",
        args.handoff_checked,
        args.questions_clear,
        args.windows_clear,
        args.orca_session or "",
    )
    if args.mode == "verify":
        meter, status = observe(args.host)
        return {"action": settle(meter, status, lambda: _status(args.host), request)}
    if args.host:
        # The process tree is read on this host, so a paired-host worker is unknown here.
        raise ObservationError("stall check runs on the worker's host")
    # Without a selector Orca also lists SSH targets, which can share a workspace path.
    return {"action": stall(_status("local"), request)}


def main(argv: list[str]) -> int:
    args = _parser().parse_args(argv)
    try:
        output = _decide(args)
    except ObservationError as error:
        output = {"action": "unknown", "reason": str(error)}
    except OSError, ValueError, TypeError, AttributeError, subprocess.TimeoutExpired:
        output = {"action": "unknown", "reason": "context observation unavailable"}
    print(json.dumps(output))
    return (
        0
        if output["action"] in ("continue", "request", "already-requested", "redispatch", "restart")
        else 1
    )


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
