"""Read context recovery eligibility without sending mail or starting a worker."""

import argparse
from dataclasses import dataclass, replace
import json
from pathlib import Path
import re
import subprocess
import sys
import time

from slopmeister.session import (
    context_bot,
    context_meter,
    launch_identity,
    process_tree,
    prompt_record,
    worker_status_activity,
    worker_status_read,
)
from slopmeister.session.context_agent import agent_tool, live_agent, text

# A worker mails its request from inside its turn, so the owner waits for that turn to end.
TURN_WAIT = 300
TURN_POLL = 5


class ObservationError(ValueError):
    """A static diagnostic safe to report without external exception data."""


def worker_action(count: int | None, sent: bool, questions: bool, windows: bool) -> str:
    if count is None:
        return "unknown"
    if count < context_meter.COMPACTIONS:
        return "continue"
    if sent:
        return "already-requested"
    return "request" if windows and questions else "protected"


def _request(workspace: Path, session: str) -> tuple[str, str] | None:
    notes = workspace / f"{workspace.name}-NOTES.md"
    if not notes.exists() and not notes.is_symlink():
        return None
    head = worker_status_activity.notes_head(notes)
    if head is None:
        raise ObservationError("unknown task notes")
    return worker_status_activity.notes_request(head, session)


def _agy(record: object, session: str) -> int | str:
    """The count agy's host read from its own store, for this conversation only."""
    if not isinstance(record, dict) or record.get("session") != session:
        return "unknown-session"
    count = record.get("compactions")
    return count if type(count) is int and count >= 0 else "unknown-figures"


def inspect(workspace: Path, *, questions_clear: bool, windows_clear: bool) -> dict:
    identity = launch_identity.read(workspace)
    if identity["tool"] == "agy":
        found = _agy(worker_status_activity.agy(workspace), identity["session_id"])
    else:
        found = context_meter.match(
            context_meter.read(None), identity["tool"], str(workspace), identity["session_id"]
        )
    count = found if isinstance(found, int) else None
    verdict, line = _request(workspace, identity["session_id"]) or ("", "")
    action = worker_action(count, verdict == "ready", questions_clear, windows_clear)
    reason = {} if count is not None else {"reason": found}
    # The owner reads exact lines, so a request it cannot read must not look as sent. The repair
    # sends that request, so it waits for a clear turn like a new one.
    if action == "request" and verdict:
        action, reason = "fix-notes", {"reason": verdict, "line": line}
    # An unknown count keeps the identity, which recovery reads even without a count.
    return {
        "task": identity["task"],
        "tool": identity["tool"],
        "session_id": identity["session_id"],
        "compactions": count,
        **reason,
        "action": action,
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


def _meter(meter: dict, request: Request) -> str | None:
    """For agy, `meter` is the record its host read from agy's own store."""
    # The shared match reads a missing session as any session, so verify names one.
    if not isinstance(request.session_id, str) or not request.session_id:
        return "unknown-session"
    if request.tool == "agy":
        found = _agy(meter, request.session_id)
    else:
        found = context_meter.match(meter, request.tool, request.workspace, request.session_id)
    if isinstance(found, str):
        return found
    return "below-threshold" if found < context_meter.COMPACTIONS else None


def _census(meter: dict, request: Request) -> bool:
    return request.tool == "agy" and isinstance(meter, dict) and meter.get("live") is True


def _wait(status: dict, request: Request, census: bool = False) -> str | None:
    agent = live_agent(status, request.workspace, request.tool, request.orca_session, census)
    if isinstance(agent, str):
        return agent
    if agent_tool(agent) != request.tool or agent.get("state") != "done":
        return "turn-not-ended"
    return "wait-not-clear" if "agentWait" not in agent or agent["agentWait"] is not None else None


def _authority(request: Request) -> str | None:
    # A bot or host-local meter has no Run, so its own address is its route as recovery owner.
    if not worker_status_activity.OWNER.fullmatch(request.owner):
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
    failure = (
        _authority(request)
        or _meter(meter, request)
        or _wait(status, request, _census(meter, request))
    )
    return failure or "redispatch"


def settle(meter: dict, status: dict, read_status, request: Request) -> str:
    """Verify, rereading Orca while only the sender's turn is still running, within a bound."""
    deadline = time.monotonic() + TURN_WAIT
    while (action := verify(meter, status, request)) == "turn-not-ended":
        if time.monotonic() + TURN_POLL > deadline:
            break
        # Rereads must show the agent whose turn runs now, so another one never lends its turn.
        if not request.orca_session:
            agent = live_agent(
                status,
                request.workspace,
                request.tool,
                request.orca_session,
                _census(meter, request),
            )
            if not isinstance(agent, dict) or not text(agent.get("orcaSessionId")):
                return "unknown-agent"
            request = replace(request, orca_session=agent["orcaSessionId"])
        time.sleep(TURN_POLL)
        status = read_status()
    return action


def _identity(status: dict, request: Request) -> str | None:
    """The ended turn must belong to the worker the roster names, on this host."""
    rows = [
        w
        for w in status["result"]["worktrees"]
        if isinstance(w, dict) and w.get("path") == request.workspace
    ]
    named = all(w.get("hostId") == "local" for w in rows) and bool(request.orca_session)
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
    binary = prompt_record.orca()
    if binary is None:
        raise ObservationError("Orca CLI unavailable")
    return _json_command(
        [
            binary,
            "worktree",
            "ps",
            "--environment",
            host or "local",
            "--limit",
            str(worker_status_read.PS_LIMIT),
            "--json",
            "--agent-wait",
        ]
    )


def observe(host: str | None, request: Request) -> tuple[dict, dict]:
    if host is not None and not re.fullmatch(r"[a-zA-Z0-9][a-zA-Z0-9._-]*", host):
        raise ObservationError("unknown host")
    if request.tool == "agy":
        # agy's count and liveness are read on its host, through the status activity read.
        found = worker_status_read.activity(host or "local", [Path(request.workspace)])
        record = found.get(request.workspace)
        return (record.get("agy") if isinstance(record, dict) else None) or {}, _status(host)
    meter = context_meter.read(host)
    if meter is None:
        raise ObservationError("Context Meter unavailable")
    return meter, _status(host)


def _parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mode", choices=("inspect", "verify", "stall", "bot"))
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
    if args.mode == "bot":
        return context_bot.decide(args.workspace.resolve(), args.questions_clear)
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
        meter, status = observe(args.host, request)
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
    except (ObservationError, context_bot.Unknown) as error:
        output = {"action": "unknown", "reason": str(error)}
    except OSError, ValueError, TypeError, AttributeError, subprocess.TimeoutExpired:
        output = {"action": "unknown", "reason": "context observation unavailable"}
    print(json.dumps(output))
    return (
        0
        if output["action"]
        in (
            "continue",
            "request",
            "already-requested",
            "fix-notes",
            "redispatch",
            "restart",
            "reset",
            "already-reset",
        )
        else 1
    )


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
