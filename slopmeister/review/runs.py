"""Check runs: the owner record a live review holds, and which runs have no live owner left."""

from bisect import bisect_left
from collections.abc import Iterator, Sequence
from contextlib import ExitStack, contextmanager
import errno
import fcntl
import json
import os
from pathlib import Path
import shlex
import stat
import subprocess

from slopmeister.slots import allocation

# The review process holds an exclusive lock on this record for its whole life. The record names
# the resolved workspace, so workspace removal can find the runs it owns.
OWNER, LEGACY, PATH_LIMIT = "owner", "finished", 4096
# A system-wide lsof read takes seconds on a busy machine, more under load.
LSOF_TIMEOUT = 300


def state() -> Path:
    """Slopmeister's state directory, which holds the check runs."""
    root = Path(os.environ.get("XDG_STATE_HOME", ""))
    if not root.is_absolute():
        root = Path.home() / ".local/state"
    return (root / "slopmeister").resolve()


def listing() -> list[Path]:
    """The check runs, never a linked one. A missing directory has none."""
    try:
        with os.scandir(state() / "checks") as entries:
            return [
                Path(entry.path)
                for entry in entries
                if entry.name.startswith("run-") and entry.is_dir(follow_symlinks=False)
            ]
    except FileNotFoundError:
        return []


def claim(root: Path, workspace: Path) -> int:
    """Record the run's workspace and hold its lock until this process closes it or exits."""
    descriptor = os.open(root / OWNER, os.O_CREAT | os.O_EXCL | os.O_WRONLY | os.O_NOFOLLOW, 0o600)
    try:
        fcntl.flock(descriptor, fcntl.LOCK_EX | fcntl.LOCK_NB)
        os.write(descriptor, str(workspace).encode())
    except BaseException:
        os.close(descriptor)
        raise
    return descriptor


def workspace(run: Path) -> bytes:
    """The workspace the run's owner record or legacy finished record names, empty without one."""
    for name in (OWNER, LEGACY):
        try:
            descriptor = os.open(run / name, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
        except FileNotFoundError, NotADirectoryError:
            continue
        except OSError as error:
            # A linked record is refused by O_NOFOLLOW, never followed.
            if error.errno == errno.ELOOP:
                return b""
            raise
        with os.fdopen(descriptor, "rb") as stream:
            if not stat.S_ISREG(os.fstat(descriptor).st_mode):
                return b""
            return stream.read(PATH_LIMIT + 1)
    return b""


class Census:
    """One fresh read of every path an open process uses, its working directory, programs,
    mapped and open files. An unreadable census makes every path count as used."""

    def __init__(self) -> None:
        self.problem, self.names = "", []
        try:
            result = subprocess.run(
                ["lsof", "-n", "-w", "-Fpn"], capture_output=True, text=True,
                errors="replace", timeout=LSOF_TIMEOUT,
            )  # fmt: skip
        except (OSError, subprocess.SubprocessError) as error:
            self.problem = f"process census failed: {error}"
            return
        if result.returncode:
            self.problem = f"process census failed: lsof exit {result.returncode}"
            return
        # This process holds the owner locks it takes, which would make every run look used.
        own, mine, names = f"p{os.getpid()}", False, []
        for line in result.stdout.splitlines():
            if line[:1] == "p":
                mine = line == own
            elif line[:1] == "n" and not mine:
                names.append(line[1:])
        self.names = sorted(names)

    def busy(self, path: Path) -> str:
        """Why the path still has a user, empty when no process uses anything inside it."""
        if self.problem:
            return self.problem
        text, inside = str(path), f"{path}/"
        names = self.names
        exact, below = bisect_left(names, text), bisect_left(names, inside)
        used = (exact < len(names) and names[exact] == text) or (
            below < len(names) and names[below].startswith(inside)
        )
        return "a process uses it" if used else ""


def _leases() -> dict[str, str]:
    """Each check run a slot check lease names, held or left for recovery, with its recovery."""
    named = {}
    for record in allocation.state_path().glob(f"*-slot*/{allocation.TESTER_RECORD}"):
        lease = json.loads(record.read_text())
        run = lease.get("run") if isinstance(lease, dict) else None
        if not isinstance(run, str):
            continue  # A legacy separate tester record names no check run.
        fields = (lease.get(key) for key in ("repository", "target", "name"))
        recovery = " ".join(shlex.quote(str(field)) for field in fields)
        named[run] = (
            f"slot check lease, recover with task slot:down -- {recovery} "
            f"--slot {shlex.quote(str(lease.get('slot')))}"
        )
    return named


@contextmanager
def held(runs: Sequence[Path]) -> Iterator[tuple[dict[Path, str], Census]]:
    """Take each run's owner lock, then read processes and slot leases once. Yield why each run
    with a live owner stays, and the census. Delete inside the block, the locks are still held."""
    with ExitStack() as stack:
        locked = {run: _lock(stack, run) for run in runs}
        census = Census()
        try:
            leases, unreadable = _leases(), ""
        except (OSError, ValueError) as error:
            leases, unreadable = {}, f"slot leases unreadable: {error}"
        reasons = {
            run: locked[run] or unreadable or leases.get(str(run)) or census.busy(run)
            for run in runs
        }
        yield {run: reason for run, reason in reasons.items() if reason}, census


def _lock(stack: ExitStack, run: Path) -> str:
    """Take the run's owner lock until the stack closes. Why the run stays, empty once held."""
    try:
        descriptor = os.open(run / OWNER, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
    except FileNotFoundError:
        return ""  # A legacy run without an owner record has no lock to take.
    except OSError as error:
        return f"owner record unreadable: {error.strerror}"
    stack.callback(os.close, descriptor)
    try:
        fcntl.flock(descriptor, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except OSError as error:
        live = error.errno in {errno.EAGAIN, errno.EWOULDBLOCK}
        return "live owner" if live else f"owner lock failed: {error.strerror}"
    return ""
