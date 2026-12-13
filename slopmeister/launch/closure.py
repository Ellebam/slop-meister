from __future__ import annotations

from dataclasses import dataclass, field
import os
import signal
import subprocess
import time

from slopmeister.launch import account_resume, terminal, workspace
from slopmeister.launch.model import SEPARATE_TOOLS, Launch, Stop, plain
from slopmeister.session import launch_identity, repositories, worker_status_activity
from slopmeister.threads import occupants as inventory
from slopmeister.threads.occupants import Process

POLL_ATTEMPTS, POLL_SECONDS = 20, 0.5


@dataclass
class Closure:
    launch: Launch
    caller: Process | None = None
    attempted: bool = False
    old: Process | None = None
    owned: list[Owned] = field(default_factory=list)


@dataclass(frozen=True)
class Owned:
    pid: int
    depth: int
    signature: str


def fail(closure: Closure, message: str) -> Exception:
    state = "predecessor closure was not attempted"
    if closure.attempted:
        state = "predecessor closure was attempted and may be incomplete"
    if closure.caller is not None:
        return plain(
            f"shutdown: {message}; {state}; workspace kept; "
            "inspect the worker and terminal before recovery"
        )
    return plain(
        f"redispatch: {message}, no replacement started; {state}; "
        "resolve the error and retry the same name with --redispatch"
    )


def census(closure: Closure) -> list[Process]:
    """Workspace and runtime identity decide ownership; argv is never printed, it holds kickoffs."""
    launch = closure.launch
    try:
        return inventory.census(str(launch.claude_wt), launch.name)
    except inventory.CensusError as failure:
        raise fail(closure, str(failure)) from failure


def _outside_resumes(closure: Closure, processes: list[Process], session_id: str) -> list[Process]:
    workspace = closure.launch.claude_wt
    try:
        if not account_resume.spared(processes, workspace, session_id):
            raise fail(closure, "--resume refused: another agent runs in the workspace, inspect it")
        outside = account_resume.outside_resumes(processes, session_id)
    except inventory.CensusError as failure:
        raise fail(closure, str(failure)) from failure
    if outside and account_resume.resume_workspaces().get(session_id) != {workspace}:
        raise fail(closure, "the outside resume does not identify this workspace uniquely")
    return outside


def _select(closure: Closure) -> Process | None:
    launch = closure.launch
    processes = census(closure)
    for process in processes:
        if process.named and not process.inside:
            raise fail(closure, f"named PID {process.pid} belongs to a different workspace")
    occupying = [p for p in processes if p.inside]
    candidates = [p for p in processes if p.named] or occupying
    if launch.resume:
        candidates = occupying + _outside_resumes(closure, processes, launch.resume)
    if len(occupying) > 1 or len(candidates) > 1:
        pids = ", ".join(str(p.pid) for p in (candidates if launch.resume else occupying))
        raise fail(closure, f"multiple agents occupy {launch.claude_wt} (PIDs {pids})")
    return candidates[0] if candidates else None


def _handle(closure: Closure) -> str | None:
    """Read before anything stops, a replacement would overwrite the only record of the tab."""
    # The session ID proves which outside process to stop, but does not bind it to a terminal.
    if closure.old is not None and not closure.old.inside:
        return None
    saved = closure.launch.orca_file
    if not saved.is_file():
        return None
    listed = terminal.terminals() if terminal.ready() else None
    if listed is None or None in listed.values():
        raise fail(closure, "Orca is unreachable, the predecessor terminal cannot be checked")
    handle = saved.read_text().strip()
    return handle if listed.get(handle) == str(closure.launch.orca_workspace) else None


def _saved_work(launch: Launch, tool: str, handle: str) -> bool:
    root = launch.claude_wt
    try:
        if not worker_status_activity.own_folder(root) or launch.wt.resolve() != root:
            return False
        workspace.scratch(launch)
        launch_identity.read(root, tool, own=False)
        if not launch.directory and repositories.members(root)[0]["branch"] != launch.name:
            return False
    except OSError, ValueError, KeyError, TypeError, subprocess.SubprocessError, Stop:
        return False
    saved = worker_status_activity.notes_head(launch.orca_file)
    notes = worker_status_activity.notes_head(root / f"{launch.name}-NOTES.md")
    return bool(saved and saved.strip() == handle and notes and notes.strip())


def _retry(closure: Closure, handle: str, listed: dict[str, str | None]) -> bool:
    # Never repeat close(). A worker that arrived during the wait must not be stopped.
    launch = closure.launch
    if not launch.redispatch or launch.resume or closure.caller is not None:
        return False
    here = [key for key, path in listed.items() if path == str(launch.orca_workspace)]
    if None in listed.values() or here != [handle]:
        return False
    if closure.old is None or not _saved_work(launch, closure.old.kind, handle):
        return False
    gone = all(_signature(closure, item.pid) is None for item in closure.owned)
    return gone and _select(closure) is None


def _close_terminal(closure: Closure, handle: str) -> None:
    closure.attempted = True
    deadline = time.monotonic() + POLL_ATTEMPTS * POLL_SECONDS
    killed = terminal.close(handle, timeout=POLL_ATTEMPTS * POLL_SECONDS)
    while (remaining := deadline - time.monotonic()) > 0:
        listed = terminal.terminals(timeout=remaining)
        if listed is not None and handle not in listed:
            return
        time.sleep(min(POLL_SECONDS, max(0, deadline - time.monotonic())))
    # Closing is asynchronous. Check once more even when the last call used the budget.
    listed = terminal.terminals(timeout=POLL_SECONDS)
    if listed is not None and handle not in listed:
        return
    if killed and listed is not None and _retry(closure, handle, listed):
        print("plot-session: stale terminal listing, retrying redispatch once")
        return
    reason = "close confirmed" if killed else "close unconfirmed"
    raise fail(closure, f"predecessor terminal {handle} did not close ({reason})")


def unchanged(closure: Closure) -> bool:
    old = closure.old
    if closure.launch.resume:
        return _select(closure) == old
    assert old is not None
    processes = census(closure)
    return any(p.pid == old.pid and p.signature == old.signature and p.inside for p in processes)


def _signature(closure: Closure, pid: int) -> str | None:
    try:
        return inventory.signature(pid, living=True)
    except inventory.CensusError as error:
        raise fail(closure, str(error)) from error


def _snapshot(closure: Closure) -> None:
    assert closure.old is not None
    parents: dict[int, list[int]] = {}
    try:
        for pid, parent in inventory.parents().items():
            parents.setdefault(parent, []).append(pid)
    except inventory.CensusError as error:
        raise fail(closure, str(error)) from error
    found = [Owned(closure.old.pid, 0, closure.old.signature)]
    pending = [(closure.old.pid, 1)]
    while pending:
        parent, depth = pending.pop(0)
        for pid in parents.get(parent, []):
            signature = _signature(closure, pid)
            if signature is None:
                continue
            found.append(Owned(pid, depth, signature))
            pending.append((pid, depth + 1))
    closure.owned = sorted(found, key=lambda item: (-item.depth, item.pid))


def _preflight_signals(closure: Closure) -> None:
    for process in closure.owned:
        current = _signature(closure, process.pid)
        if current is None:
            continue
        if current != process.signature:
            raise fail(closure, f"captured PID {process.pid} identity changed before termination")
        try:
            os.kill(process.pid, 0)
        except ProcessLookupError:
            continue
        except PermissionError as error:
            raise fail(closure, f"captured PID {process.pid} cannot be signalled") from error


def _terminate(closure: Closure, process: Owned) -> None:
    current = _signature(closure, process.pid)
    if current is None:
        return
    if current != process.signature:
        # An exiting child can change identity between snapshots; only absence is safe to skip.
        if _signature(closure, process.pid) is None:
            return
        raise fail(closure, f"captured PID {process.pid} identity changed before termination")
    closure.attempted = True
    try:
        os.kill(process.pid, signal.SIGTERM)
    except ProcessLookupError:
        return
    except PermissionError as error:
        raise fail(closure, f"captured PID {process.pid} became unsignallable") from error
    for _ in range(POLL_ATTEMPTS):
        if _signature(closure, process.pid) != process.signature:
            return
        time.sleep(POLL_SECONDS)
    raise fail(closure, f"captured PID {process.pid} did not stop")


def close(launch: Launch, *, caller: Process | None = None) -> None:
    closure = Closure(launch, caller=caller)
    closure.old = _select(closure)
    # A shutdown matches its caller below, while a recovery names only the tool it expects.
    tools = {launch.tool, closure.old.kind} if closure.old and caller is None else set()
    if tools & set(SEPARATE_TOOLS) and len(tools) > 1:
        assert closure.old is not None
        raise fail(closure, f"a {closure.old.kind} process occupies the {launch.tool} workspace")
    if caller is not None and (
        closure.old is None
        or (closure.old.pid, closure.old.signature) != (caller.pid, caller.signature)
    ):
        raise fail(closure, "calling worker identity changed before shutdown")
    handle = _handle(closure)
    if (closure.old or launch.resume) and not unchanged(closure):
        raise fail(closure, "predecessor PID identity changed")
    if closure.old:
        _snapshot(closure)
        _preflight_signals(closure)
    if closure.old:
        for process in closure.owned:
            _terminate(closure, process)
    # A tab with no live agent may already serve as someone's shell, so it stays open.
    if handle and closure.old:
        _close_terminal(closure, handle)
    closure.launch.orca_file.unlink(missing_ok=True)
    print(
        "plot-session: predecessor closed"
        if closure.old
        else "plot-session: no predecessor, recovering existing workspace"
    )
