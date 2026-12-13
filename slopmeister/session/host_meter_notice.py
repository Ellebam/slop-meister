"""Sanitized failure logging and one-shot manager notification for per-host redispatch."""

from __future__ import annotations

from pathlib import Path
import re
import sys
from typing import Protocol

from slopmeister.session import comm_wire, prompt_record


class _Target(Protocol):
    @property
    def workspace(self) -> Path: ...

    @property
    def identity(self) -> dict: ...

    @property
    def state(self) -> dict: ...


ANSI = re.compile(r"\x1b(?:\[[0-9;?]*[ -/]*[@-~]|\][^\x07\x1b]*(?:\x07|\x1b\\))")
PAUSE_REASON = re.compile(r'(is paused until [^,]+), reason "(?:\\.|[^"\\])*(?:"|$)')
ERROR_LIMIT = 200


def _single_line(text: str) -> str:
    stripped = ANSI.sub("", text)
    printable = "".join(ch if ch.isprintable() else " " for ch in stripped)
    return " ".join(printable.split())


def _fallback_error(returncode: int) -> str:
    return (
        f"launcher exited {returncode}" if returncode != 0 else "launcher did not report delivery"
    )


def _echoes_kickoff(line: str, kickoff: str) -> bool:
    return any(item in line for raw in kickoff.splitlines() if (item := _single_line(raw)))


def last_error_line(stderr: str, returncode: int, kickoff: str) -> str:
    """Only the launcher's own final stderr line, sanitized and cut to a fixed length."""
    raw_lines = [line for line in stderr.splitlines() if line.strip()]
    if not raw_lines:
        return _fallback_error(returncode)
    cleaned = _single_line(raw_lines[-1])
    if not cleaned or _echoes_kickoff(cleaned, kickoff):
        return _fallback_error(returncode)
    return PAUSE_REASON.sub(r"\1, reason [redacted]", cleaned)[:ERROR_LIMIT]


def manager_route(raw: object) -> tuple[list[str], str] | None:
    """Validated Orca bot route from saved state.json, or None when unmanaged or invalid."""
    if not isinstance(raw, str) or not raw:
        return None
    try:
        route_args, to_arg, is_bot = comm_wire.parse_target(raw)
    except comm_wire.CommError:
        return None
    if not is_bot or route_args == ["--on", "local"]:
        return None
    return route_args, to_arg


def _notify_manager(
    route: tuple[list[str], str], workspace: Path, identity: dict, error: str
) -> bool:
    task = _single_line(str(identity["task"]))
    binary = prompt_record.orca()
    if binary is None:
        print(
            f"host-meter: manager notice failed for {task}: Orca CLI unavailable",
            file=sys.stderr,
        )
        return False
    route_args, to_arg = route
    cmd = [
        "orchestration",
        "send",
        *route_args,
        "--to",
        to_arg,
        "--type",
        "status",
        "--subject",
        f"Redispatch failed: {task}",
        "--body-file",
        "-",
        "--json",
        "--full",
    ]
    body = (
        "Automatic context redispatch failed on this host and will not retry.\n"
        f"Task: {task}\n"
        f"Workspace: {workspace}\n"
        f"Tool: {identity['tool']}\n"
        f"Session: {identity['session_id']}\n"
        f"Error: {error}\n"
        "This notice is information and grants nothing.\n"
    )
    sent, _msg_id, _req_id, send_err = comm_wire.send_once(binary, cmd, body)
    if sent is not True:
        print(
            f"host-meter: manager notice failed for {task}: {_single_line(send_err)[:ERROR_LIMIT]}",
            file=sys.stderr,
        )
        return False
    return True


def report_failure(target: _Target, outcome: str, error: str) -> dict[str, object]:
    """Write one short error line to stderr and mail the worker's manager bot once when present."""
    workspace, identity, state = target.workspace, target.identity, target.state
    task = _single_line(str(identity["task"]))
    clean_error = _single_line(error)[:ERROR_LIMIT] or outcome
    print(f"host-meter: {outcome} for {task}: {clean_error}", file=sys.stderr)
    extra: dict[str, object] = {"error": clean_error}
    if route := manager_route(state.get("manager_run")):
        extra["manager_notified"] = _notify_manager(route, workspace, identity, clean_error)
    return extra
