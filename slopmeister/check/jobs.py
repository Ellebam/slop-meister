"""One check is one child process with its own private root and log."""

from dataclasses import dataclass, field
import os
from pathlib import Path
import signal
import subprocess
import threading
import time
from typing import TextIO

from slopmeister.check import ownership
from slopmeister.errors import UsageError

CHECK_TIMEOUT, EXIT_TIMEOUT, EXIT_UNSTARTED = 900, 124, 125
TIMEOUT_ENV = "SLOPMEISTER_CHECK_TIMEOUT_SECONDS"
GROUP_STOP_TIMEOUT, PROCESS_INSPECT_TIMEOUT, POLL_INTERVAL = 4, 2, 0.02


@dataclass(frozen=True)
class Check:
    id: str
    argv: tuple[str, ...]
    layer: str = "portable"
    kind: str = "tests"
    phase: str = "parallel"
    seconds: float = 1


@dataclass
class Context:
    cwd: Path
    logs: Path
    child_umask: int = -1
    lock: threading.Lock = field(default_factory=threading.Lock)
    cancelled: threading.Event = field(default_factory=threading.Event)
    active: dict[str, subprocess.Popen] = field(default_factory=dict)


def wait_unreaped(
    process: subprocess.Popen, timeout: float, cancelled: threading.Event | None = None
) -> bool:
    """Observe exit while retaining the leader as the process-group ownership anchor."""
    deadline = time.monotonic() + timeout
    while True:
        if cancelled is not None and cancelled.is_set():
            return False
        try:
            options = os.WEXITED | os.WNOHANG | os.WNOWAIT
            exited = os.waitid(os.P_PID, process.pid, options)
        except ChildProcessError as error:
            message = f"process leader {process.pid} was reaped outside its owner"
            raise RuntimeError(message) from error
        if exited is not None:
            return True
        if time.monotonic() >= deadline:
            raise subprocess.TimeoutExpired(process.args, timeout)
        time.sleep(POLL_INTERVAL)


def stop_group(process: subprocess.Popen) -> None:
    """Stop the owned group while its unreaped leader still reserves the group ID."""
    deadline = time.monotonic() + GROUP_STOP_TIMEOUT
    if ownership.identity(process.pid):
        _signal(process.pid, signal.SIGTERM)
        graceful = min(deadline, time.monotonic() + GROUP_STOP_TIMEOUT / 2)
        while _group_identities(process.pid) and time.monotonic() < graceful:
            time.sleep(POLL_INTERVAL)
    while remaining := _group_identities(process.pid):
        if time.monotonic() >= deadline:
            raise RuntimeError(
                f"owned process group {process.pid} still active: {sorted(remaining)}"
            )
        _signal(process.pid, signal.SIGKILL)
        time.sleep(POLL_INTERVAL)
    getattr(process, "reap", process.wait)(timeout=max(POLL_INTERVAL, deadline - time.monotonic()))


def _group_identities(group_id: int) -> dict[int, str | None]:
    rows = subprocess.run(
        ["ps", "-axo", "pid=,pgid=,stat="],
        capture_output=True,
        text=True,
        check=True,
        timeout=PROCESS_INSPECT_TIMEOUT,
    ).stdout.splitlines()
    owned = {}
    for pid_text, group, status in map(str.split, rows):
        if int(group) == group_id and not status.startswith("Z"):
            pid = int(pid_text)
            if birth := ownership.identity(pid):
                owned[pid] = birth
    return owned


def _signal(pid: int, signum: signal.Signals) -> None:
    try:
        os.killpg(pid, signum)
    except ProcessLookupError:
        pass
    except PermissionError as error:
        raise PermissionError(f"{signum.name}: {error}") from error


def _cleanup(root: Path, stream) -> bool:
    try:
        ownership.stop_run(root)
        ownership.remove(root)
    except (OSError, RuntimeError, subprocess.SubprocessError) as error:
        stream.write(f"cleanup failed: {error}\n")
        return False
    return True


def _stop_child(process: subprocess.Popen, stream) -> None:
    try:
        stop_group(process)
    except (OSError, RuntimeError, subprocess.SubprocessError) as error:
        stream.write(f"cleanup failed: {error}\n")


def _environment(job_root: Path) -> dict[str, str]:
    # A gate run inside a test keeps the outer folder so the outer job still stops its jobs.
    inherited = os.environ.get(ownership.ROOT_VARIABLE)
    marker = f"{inherited}:{job_root}" if inherited else str(job_root)
    return dict(os.environ, TMPDIR=str(job_root), **{ownership.ROOT_VARIABLE: marker})


@dataclass
class Launch:
    check: Check
    env: dict[str, str]
    stream: TextIO


def execution_timeout() -> int:
    message = f"{TIMEOUT_ENV} must be a positive integer"
    try:
        seconds = int(os.environ.get(TIMEOUT_ENV, CHECK_TIMEOUT))
    except ValueError as error:
        raise UsageError(message) from error
    if seconds < 1:
        raise UsageError(message)
    return seconds


def _run_child(launch: Launch, context: Context) -> int:
    check, limit = launch.check, execution_timeout()
    with context.lock:
        if context.cancelled.is_set():
            return EXIT_UNSTARTED
        process = subprocess.Popen(
            check.argv,
            cwd=context.cwd,
            stdout=launch.stream,
            stderr=subprocess.STDOUT,
            start_new_session=True,
            umask=context.child_umask,
            env=launch.env,
        )
        context.active[check.id] = process
    try:
        if not wait_unreaped(process, limit, context.cancelled):
            _stop_child(process, launch.stream)
            return EXIT_UNSTARTED
        return process.wait()
    except subprocess.TimeoutExpired:
        print(
            f"Check exceeded its {limit}-second execution limit. "
            f"Raise with {TIMEOUT_ENV}=<seconds>.",
            file=launch.stream,
            flush=True,
        )
        _stop_child(process, launch.stream)
        return EXIT_TIMEOUT
    except BaseException:
        _stop_child(process, launch.stream)
        raise
    finally:
        with context.lock:
            context.active.pop(check.id, None)


def _new_job(check: Check, context: Context) -> tuple[Path, dict, Path]:
    root, owner = ownership.new_run()
    return root, owner, context.logs / (check.id + ".log")


def execute(check: Check, context: Context) -> dict | None:
    began, began_at = time.monotonic(), ownership.utc()
    job_root, job_owner, output = _new_job(check, context)
    with output.open("w") as stream:
        try:
            launch = Launch(check, _environment(job_root), stream)
            rc = _run_child(launch, context)
        except (OSError, UsageError) as error:
            stream.write(str(error) + "\n")
            rc = EXIT_UNSTARTED
        finally:
            cleanup_ok = _cleanup(job_root, stream)
    rc = 1 if not cleanup_ok and rc == 0 else rc
    if rc == EXIT_UNSTARTED and context.cancelled.is_set():
        return None
    return {
        "id": check.id,
        "returncode": rc,
        "owner": job_owner,
        "started_at": began_at,
        "finished_at": ownership.utc(),
        "elapsed_seconds": time.monotonic() - began,
        "log": str(output),
    }
