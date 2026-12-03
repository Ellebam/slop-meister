"""The profile's two locks: the runtime lock for start and close, and Chrome's own profile lock."""

from collections.abc import Iterator
from contextlib import contextmanager
import fcntl
import os
from pathlib import Path
import signal
import time

from slopmeister.session.service_actions.native_process import process

# Chrome points this link in its profile at its own process as host-pid while it runs.
PROFILE_LOCK = "SingletonLock"
# The keeper closes its Chrome on a stop signal and exits within 15 seconds.
STOP_SECONDS = 20
STALE = "BROWSER_START_FAILED: a keeper missing from the page tool's list still holds the profile"


@contextmanager
def locked(runtime: Path) -> Iterator[None]:
    """One start or close of a profile at a time, so a keeper is never closed under a new state."""
    descriptor = os.open(runtime / "lock", os.O_RDWR | os.O_CREAT | os.O_NOFOLLOW, 0o600)
    try:
        fcntl.flock(descriptor, fcntl.LOCK_EX)
        yield
    finally:
        os.close(descriptor)


def holders(folder: Path, daemon: Path) -> list[tuple[int, list[str]]]:
    """The keeper and the Chrome the profile lock names, each proven by its exact arguments."""
    try:
        number = os.readlink(folder / PROFILE_LOCK).rpartition("-")[2]
    except OSError:
        return []
    chrome = running(int(number)) if number.isdigit() else None
    if chrome is None or f"--user-data-dir={folder}" not in chrome[1]:
        return []
    keeper = running(chrome[0])
    if keeper is None or keeper[1][1:2] != [str(daemon)] or f"--profile={folder}" not in keeper[1]:
        return []
    return [(chrome[0], keeper[1]), (int(number), chrome[1])]


def running(pid: int) -> tuple[int, list[str]] | None:
    """The parent and arguments of a live process this user may inspect."""
    try:
        _, argv, parent = process(pid)
    except ValueError, OSError:
        return None
    return parent, argv


def stop_stale(folder: Path, daemon: Path) -> None:
    """Stop a keeper and Chrome that hold the profile while the page tool lists no keeper.

    macOS deletes old files under /tmp, the keeper's session record among them, while the keeper
    and its Chrome keep running. A new Chrome would then fail on the profile lock. Only the keeper
    receives the signal and closes its Chrome itself, so no cached Chrome process number is reused.
    """
    found = holders(folder, daemon)
    if not found:
        return
    try:
        os.kill(found[0][0], signal.SIGTERM)
    except ProcessLookupError:
        pass
    except OSError:
        raise ValueError(STALE) from None
    deadline = time.monotonic() + STOP_SECONDS
    # A keeper still exiting would delete the new keeper's socket, so both must be gone.
    while any((running(pid) or (0, []))[1] == argv for pid, argv in found):
        if time.monotonic() > deadline:
            raise ValueError(STALE)
        time.sleep(0.25)
