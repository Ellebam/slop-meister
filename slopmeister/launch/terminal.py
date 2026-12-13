"""The Orca seam: open a command in an Orca terminal, name the workspace, list, close, forget."""

from __future__ import annotations

import json
import os
from pathlib import Path
import re
import subprocess
import time

from slopmeister import paths
from slopmeister.errors import SlopmeisterError

# The Mac app bundle's copy, the /usr/local/bin link is readable only by root there. On Linux
# the package's own link, because a bare `orca` is the GNOME screen reader.
ORCA = {
    "darwin": "/Applications/Orca.app/Contents/Resources/bin/orca",
    "linux": "/usr/bin/orca-ide",
}
TIMEOUT = 30
LIST_LIMIT = "1000"
# Orca saw a new checkout after 1 s in a measured run.
SHOW_WAIT = 10
SHOW_POLL = 0.25
# Orca hands its start environment to every terminal it opens, never an agent's session. Omit
# TMPDIR so macOS supplies DARWIN_USER_TEMP_DIR rather than a long worktree scratch that overflows
# Orca Computer Use's 104-byte Unix socket path limit or vanishes when the worktree is removed.
START_ENV = ("HOME", "USER", "LOGNAME", "PATH", "SHELL", "LANG")
# A Linux desktop app opens no window without its session's display and bus.
LINUX_SESSION_ENV = (
    "DISPLAY",
    "WAYLAND_DISPLAY",
    "XDG_RUNTIME_DIR",
    "DBUS_SESSION_BUS_ADDRESS",
    "XAUTHORITY",
)
# A paired-host selector would point a local removal at another machine's Orca.
REMOTE_SELECTORS = ("ORCA_ENVIRONMENT", "ORCA_PAIRING_CODE")


def binary() -> str:
    return os.environ.get("PLOT_SESSION_ORCA") or ORCA[paths.platform()]


def orca(
    *args: str,
    env: dict[str, str] | None = None,
    checked: bool = False,
    timeout: float = TIMEOUT,
) -> dict | None:
    """Orca answers ok even while its app is closed, so callers read the result itself."""
    try:
        done = subprocess.run(
            [binary(), *args, "--json"], capture_output=True, text=True, timeout=timeout, env=env
        )
        reply = json.loads(done.stdout)
    except (OSError, ValueError, subprocess.TimeoutExpired) as error:
        if checked:
            reason = (
                "timeout" if isinstance(error, subprocess.TimeoutExpired) else "unreadable_reply"
            )
            if isinstance(error, OSError):
                reason = "execution_failed"
            raise SlopmeisterError(reason) from None
        return None
    if not isinstance(reply, dict) or reply.get("ok") is not True:
        if checked:
            error = reply.get("error") if isinstance(reply, dict) else None
            code = error.get("code") if isinstance(error, dict) else None
            safe = isinstance(code, str) and re.fullmatch(r"[A-Za-z][A-Za-z0-9_-]{0,63}", code)
            raise SlopmeisterError(code if safe else "unreadable_reply")
        return None
    result = reply.get("result")
    return result if isinstance(result, dict) else {}


def _local() -> dict[str, str]:
    return {key: value for key, value in os.environ.items() if key not in REMOTE_SELECTORS}


def _usable(env: dict[str, str] | None = None) -> bool:
    status = orca("status", env=env) or {}
    app, runtime = status.get("app") or {}, status.get("runtime") or {}
    return bool(app.get("running") and runtime.get("reachable"))


def ready() -> bool:
    """A closed Orca is started once, `orca open` waits for its runtime itself."""
    if _usable():
        return True
    names = START_ENV + (LINUX_SESSION_ENV if paths.platform() == "linux" else ())
    orca("open", env={key: os.environ[key] for key in names if key in os.environ})
    return _usable()


def register(repo: Path, folder: bool = False) -> None:
    listed = orca("repo", "list") or {}
    known = {entry.get("path"): entry for entry in listed.get("repos", [])}
    if str(repo) not in known:
        orca("repo", "add", "--path", str(repo), *(("--kind", "folder") if folder else ()))
    # Orca hides worktrees it did not create by default, and a hidden worker has no agent row.
    if not folder and known.get(str(repo), {}).get("externalWorktreeVisibility") != "show":
        orca("repo", "set", "--repo", f"path:{repo}", "--external-worktree-visibility", "show")


def repos() -> dict[str, str] | None:
    """Path to id of each path the local Orca lists once, None while it is closed or refuses."""
    if not os.access(binary(), os.X_OK):
        return {}
    if not _usable(_local()):
        return None
    listed = orca("repo", "list", env=_local())
    if listed is None:
        return None
    rows = listed.get("repos", [])
    paths = [entry.get("path") for entry in rows]
    return {
        entry.get("path"): entry.get("id") for entry in rows if paths.count(entry.get("path")) == 1
    }


def forget(worktree_id: str) -> bool:
    """Orca's CLI looks a worktree up before it removes it, so the checkout must exist again."""
    selector = ("--worktree", f"id:{worktree_id}")
    deadline = time.monotonic() + SHOW_WAIT
    while orca("worktree", "show", *selector) is None:
        if time.monotonic() > deadline:
            return False
        time.sleep(SHOW_POLL)
    return orca("worktree", "rm", *selector, "--force") is not None


def drop(setup_id: str) -> bool:
    """A folder workspace is a whole Orca project, `worktree rm` refuses its root."""
    return orca("project", "setup-delete", "--setup", setup_id, "--force", env=_local()) is not None


def create(workspace: Path, title: str, command: str) -> str:
    args = ["--worktree", f"path:{workspace}", "--title", title, "--command", command]
    created = orca("terminal", "create", *args, checked=True) or {}
    tab = created.get("terminal")
    handle = tab.get("handle") if isinstance(tab, dict) else None
    if isinstance(handle, str) and handle:
        return handle
    raise SlopmeisterError("unreadable_reply")


def name(workspace: Path, display: str, issue: str) -> bool:
    """Agent CLIs rewrite their tab titles, the workspace name and issue are what stay."""
    args = ["--worktree", f"path:{workspace}", "--display-name", display]
    if issue:
        args += ["--issue", issue]
    return orca("worktree", "set", *args) is not None


def terminals(*, timeout: float = TIMEOUT) -> dict[str, str | None] | None:
    """A handle alone protects a live name. Closure also needs unambiguous workspace paths."""
    listed = orca("terminal", "list", "--limit", LIST_LIMIT, timeout=timeout)
    if listed is None or listed.get("truncated") is not False:
        return None
    entries = listed.get("terminals")
    if not isinstance(entries, list):
        return None
    paths: dict[str, str | None] = {}
    for entry in entries:
        match entry:
            case {"handle": str(handle)} if handle:
                # Orca uses an empty string for terminals outside worktrees.
                path = entry.get("worktreePath")
                paths[handle] = path if isinstance(path, str) and handle not in paths else None
            case _:
                return None
    return paths


def close(handle: str, *, timeout: float = TIMEOUT) -> bool:
    result = orca("terminal", "close", "--terminal", handle, timeout=timeout)
    closed = result.get("close") if result else None
    return (
        isinstance(closed, dict)
        and closed.get("handle") == handle
        and closed.get("ptyKilled") is True
    )
