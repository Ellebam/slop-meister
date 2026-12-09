"""Read an agent's process tree within size and time limits, never its arguments or output."""

import os
import subprocess
import threading

MAX_OUTPUT_BYTES = 4 * 1024 * 1024
TIMEOUT = 30
# An idle Claude worker keeps only its sleep guard. Its commands, background jobs included, run
# in shells under it, and a restart stops every descendant. Codex helpers look like commands.
IDLE_HELPERS = {"claude": frozenset({"caffeinate"})}


class ReadError(ValueError):
    """A process read failed, timed out or came back incomplete."""


def capture(argv: list[str]) -> bytes:
    """Read a complete, successful output within the size and time limits, or refuse."""
    with subprocess.Popen(
        argv, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL
    ) as process:
        timer = threading.Timer(TIMEOUT, process.kill)
        timer.start()
        try:
            output = process.stdout.read(MAX_OUTPUT_BYTES + 1)
            if len(output) > MAX_OUTPUT_BYTES:
                process.kill()
            code = process.wait()
        finally:
            timer.cancel()
    # A partial process table or directory list can hide a running command or a second agent.
    if code or len(output) > MAX_OUTPUT_BYTES:
        raise ReadError("process read unavailable")
    return output


def _table() -> dict[int, tuple[int, str]]:
    table = {}
    for row in capture(["ps", "-axo", "pid=,ppid=,comm="]).decode(errors="replace").splitlines():
        pid, parent, program = row.split(None, 2)
        # macOS shows a starting or exiting program in parentheses.
        table[int(pid)] = (int(parent), os.path.basename(program.strip().strip("()")))
    if not table:
        raise ReadError("process read unavailable")
    return table


def _directories(pids: list[int]) -> dict[int, str]:
    found, current = {}, 0
    for line in (
        capture(["lsof", "-a", "-p", ",".join(map(str, pids)), "-d", "cwd", "-Fn"])
        .decode(errors="replace")
        .splitlines()
    ):
        if line[:1] == "p" and line[1:].isdigit():
            current = int(line[1:])
        elif line[:1] == "n":
            found[current] = os.path.realpath(line[1:])
    # An agent in an unknown directory could be the worker, so uniqueness is unknown.
    if set(found) != set(pids):
        raise ReadError("process read unavailable")
    return found


def _agents(table: dict[int, tuple[int, str]], tool: str, workspace: str) -> list[int]:
    named = [pid for pid, (_, program) in table.items() if program == tool]
    directories = _directories(named) if named else {}
    workspace = os.path.realpath(workspace)
    return [pid for pid in named if directories.get(pid) == workspace]


def agents(tool: str, workspace: str) -> int:
    """How many processes of a tool run in a workspace, from names only."""
    return len(_agents(_table(), tool, workspace))


def commands(tool: str, workspace: str) -> str | None:
    """Find a command running under the one agent of a tool in a workspace, from names only."""
    helpers = IDLE_HELPERS.get(tool)
    if helpers is None:
        return "unsupported-tool"
    table = _table()
    agents = _agents(table, tool, workspace)
    if len(agents) != 1:
        return "unknown-agent"
    children: dict[int, list[int]] = {}
    for pid, (parent, _) in table.items():
        children.setdefault(parent, []).append(pid)
    pending = list(children.get(agents[0], []))
    while pending:
        pid = pending.pop()
        if table[pid][1] not in helpers:
            return "running-command"
        pending += children.get(pid, [])
    return None
