"""Read worktree activity without running worker code or opening work files."""

import hashlib
import os
from pathlib import Path
import re
import sqlite3
import stat
import subprocess
import time

from slopmeister.session import context_meter, launch_identity, process_tree, prompt_record
from slopmeister.session.launch_identity import regular_file
from slopmeister.session.repositories import DIRECTORY
from slopmeister.session.service_actions.process import Run, invoke

MAX_FILES = 50_000
GIT_TIMEOUT = 3
# These leave the work unknown even where a Git error exit is an answer.
UNREAD = ("ACTION_TIMEOUT", "ACTION_OUTPUT_LIMIT")
# Git's index mode for a submodule commit.
SUBMODULE = b"160000 "


class Unread(Exception):
    """The worktree could not be read, so its activity is unknown, not absent."""


def now_ms() -> int:
    return time.time_ns() // 1_000_000


def timestamp(value: object, now: int) -> int | None:
    return value if type(value) is int and 0 < value <= now else None


def lstat(path: Path) -> os.stat_result | None:
    """None for a missing file. Any other error leaves the work unread, never removed."""
    try:
        return path.lstat()
    except FileNotFoundError, NotADirectoryError:
        return None


def dated(info: os.stat_result | None, now: int, *, work: bool = False) -> int | None:
    """A regular file's time. A work file may also be a link, dated by the link itself, since
    replacing a tracked link is a change too. A copy that keeps the source's time still changes a
    work file's change time, so a work file is dated by the later of both."""
    if info is None:
        return None
    link = work and stat.S_ISLNK(info.st_mode) and info.st_uid == os.getuid()
    if link or regular_file(info, owned=True):
        changed = max(info.st_mtime_ns, info.st_ctime_ns) if work else info.st_mtime_ns
        return timestamp(changed // 1_000_000, now)
    return None


def notes_stamp(workspace: Path, now: int) -> int | None:
    # The plot stores one task note at the root. A ticket's task ID may omit the workspace slug.
    notes = iter(workspace.glob("*-NOTES.md"))
    note = next(notes, None)
    return dated(lstat(note), now) if note is not None and next(notes, None) is None else None


def git(workspace: Path, *args: str, failed: bytes | None = None, strict: bool = False) -> bytes:
    """Git's output, or failed where the caller reads a Git error exit as an answer. A strict read
    is unread on any warning too."""
    env = {key: value for key, value in os.environ.items() if not key.startswith("GIT_")}
    command = ["git", "--no-optional-locks", "-c", "core.fsmonitor=false", "-C", str(workspace)]
    try:
        return invoke(Run([*command, *args], env, timeout=GIT_TIMEOUT, strict=strict))
    except OSError, TypeError, subprocess.TimeoutExpired:
        raise Unread from None
    except ValueError as error:
        if failed is None or (error.args and error.args[0] in UNREAD):
            raise Unread from None
        return failed


def head_stamp(workspace: Path, now: int) -> int | None:
    # A worker can commit with an old author date. The worktree HEAD reflog dates the movement.
    # A branch without commits has no reflog, so Git's error is the answer here.
    log = "log", "-g", "-1", "--no-show-signature", "--format=%gD", "--date=unix", "HEAD"
    selector = git(workspace, *log, failed=b"").strip()
    date = selector.removeprefix(b"HEAD@{").removesuffix(b"}")
    return timestamp(int(date) * 1000, now) if date.isdigit() and len(date) <= 12 else None


def _relative(name: bytes) -> Path | None:
    """The file's path in the workspace, or None for an unsafe name or the task note."""
    relative = Path(os.fsdecode(name))
    if not relative.parts or relative.is_absolute() or ".." in relative.parts:
        return None
    if len(relative.parts) == 1 and relative.name.endswith("-NOTES.md"):
        return None
    return relative


def files_stamp(workspace: Path, now: int) -> tuple[int | None, list[bytes], list[Path]]:
    """The latest file time, the changes that leave no time of their own, each named with its kind,
    and the checked-out submodules. The index enters as its digest, so a staged removal, a staged
    mode change or other staged work changes the set."""
    index = git(workspace, "ls-files", "-z", "--stage")
    # Git skips a folder it cannot open with a warning and a success exit, so a partial list of
    # untracked files is unread.
    others = git(workspace, "ls-files", "-z", "--others", "--exclude-standard", strict=True)
    entries = [entry.split(b"\t", 1) for entry in _names(index)]
    names = [name for _, name in entries] + _names(others)
    if len(names) > MAX_FILES:
        raise Unread
    undated = {b"index\0" + hashlib.sha256(index).hexdigest().encode()} if index else set()
    # A rename keeps the file's time, so the untracked names enter as their digest too.
    kept = b"\0".join(name for name in _names(others) if _relative(name))
    undated |= {b"untracked\0" + hashlib.sha256(kept).hexdigest().encode()} if kept else set()
    latest, safe_parents = 0, {workspace: True}
    for name in names:
        relative = _relative(name)
        if relative is None:
            continue
        path = workspace / relative
        if path.parent not in safe_parents:
            safe_parents[path.parent] = path.parent.resolve() == path.parent
        # Below a linked folder Git sees a tracked file as removed. The link's target stays unread,
        # so an edit outside the worktree changes nothing here.
        info = lstat(path) if safe_parents[path.parent] else None
        if info is None:
            undated.add(b"removed\0" + name)
            continue
        latest = max(latest, dated(info, now, work=True) or 0)
        if regular_file(info, owned=True) and info.st_mode & stat.S_IXUSR:
            undated.add(b"executable\0" + name)
    return latest or None, sorted(undated), submodules(workspace, entries)


def submodules(workspace: Path, entries: list[list[bytes]]) -> list[Path]:
    """The checked-out submodules, whose files their parent's file list leaves out."""
    found = []
    for stage, name in entries:
        relative = _relative(name)
        if stage.startswith(SUBMODULE) and relative and marked(workspace / relative):
            found.append(workspace / relative)
    return found


def tree_stamp(workspace: Path, now: int) -> tuple[int | None, list[bytes]]:
    """A directory session's latest file time and the digest of its file names and modes, since no
    Git lists its files. Hidden folders hold the launcher's configuration and stay unread."""
    latest, seen, names = 0, 0, hashlib.sha256()
    for root, folders, files in os.walk(workspace, onerror=_unread):
        here = Path(root)
        linked = [name for name in folders if (here / name).is_symlink()]
        folders[:] = sorted(name for name in folders if name not in linked and name[0] != ".")
        entries = sorted(files + linked)
        seen += len(folders) + len(entries)
        if seen > MAX_FILES:
            raise Unread
        for name in entries:
            path = here / name
            if _relative(os.fsencode(path.relative_to(workspace))) is None:
                continue
            info = lstat(path)
            latest = max(latest, dated(info, now, work=True) or 0)
            names.update(os.fsencode(path) + b"\0%d\0" % (info.st_mode if info else 0))
    return latest or None, [b"files\0" + names.hexdigest().encode()]


def _unread(error: OSError) -> None:
    raise error


def _names(output: bytes) -> list[bytes]:
    return output[:-1].split(b"\0") if output else []


def marked(folder: Path) -> bool:
    """Whether the folder holds a Git marker. A folder that cannot be searched is unread, never
    a folder without Git."""
    return lstat(folder / ".git") is not None


def own_folder(path: Path) -> bool:
    return path.resolve(strict=True) == path and owned_directory(path.lstat())


def owned_directory(info: os.stat_result) -> bool:
    return stat.S_ISDIR(info.st_mode) and info.st_uid == os.getuid()


def repositories(workspace: Path) -> list[Path]:
    """The workspace and its companion repositories, whose files the workspace's Git ignores. The
    activity read adds their submodules."""
    folder = workspace / DIRECTORY
    if folder.is_symlink():
        raise Unread
    inside = sorted(folder.iterdir()) if folder.is_dir() else []
    return [workspace, *(path for path in inside if marked(path))]


def stamps(folder: Path, now: int) -> tuple[int, list[bytes], list[Path]]:
    """The latest work time, the changes without a time and the submodules to read next. A folder
    without Git is a directory session."""
    if not marked(folder):
        files, undated = tree_stamp(folder, now)
        return files or 0, undated, []
    files, undated, nested = files_stamp(folder, now)
    # Without a reflog a commit of staged work leaves no time, so the commit itself enters the set.
    # An unborn HEAD has no commit, and Git's error is the answer here.
    head = git(folder, "rev-parse", "-q", "--verify", "HEAD^{commit}", failed=b"").strip()
    undated.append(b"head\0" + head)
    return max(head_stamp(folder, now) or 0, files or 0), undated, nested


REQUEST_PREFIX = "Context redispatch request:"
OWNER_PREFIX = "Context recovery owner:"
HOST_OWNER = "host:local"
OWNER = re.compile(rf"host:[a-z0-9][a-z0-9-]*|{prompt_record.BOT.pattern}|run:run_[a-zA-Z0-9_-]+")
# Restart essentials, including both lines, belong in the first 8 KB.
NOTES_HEAD = 8192
LIST_MARKERS = ("- ", "* ", "+ ")


def notes_head(path: Path) -> str | None:
    """The whole lines in the first 8 KB of these notes, or None unless they are a regular file of
    this user. A line cut at the limit could name another owner, so it is left out."""
    try:
        with os.fdopen(launch_identity.open_nofollow(path), "rb") as stream:
            if not launch_identity.regular_file(os.fstat(stream.fileno()), owned=True):
                return None
            head = stream.read(NOTES_HEAD + 1)
    except OSError:
        return None
    whole = head if len(head) <= NOTES_HEAD else head[: head.rfind(b"\n") + 1]
    return whole.decode("utf-8", errors="replace")


def notes_values(head: str, prefix: str) -> list[str]:
    """What follows this prefix on each line that starts with it, after at most one list marker."""
    lines = [line.strip() for line in head.splitlines()]
    plain = [line[2:] if line.startswith(LIST_MARKERS) else line for line in lines]
    return [line.removeprefix(prefix).strip() for line in plain if line.startswith(prefix)]


def notes_request(head: str, session: str) -> tuple[str, str] | None:
    """None without a request for this session, else `ready` or the kind of line that blocks it,
    with that line. The worker's own check and the host timer both read it, so they agree."""
    asked = [value for value in notes_values(head, REQUEST_PREFIX) if session in value]
    if not asked:
        return None
    if bad := [value for value in asked if value != session]:
        return "bad-request-line", f"{REQUEST_PREFIX} {bad[0]}"
    owners = notes_values(head, OWNER_PREFIX)
    if len(owners) != 1 or not OWNER.fullmatch(owners[0]):
        return "bad-owner-line", f"{OWNER_PREFIX} {', '.join(owners) or 'missing'}"
    return "ready", ""


def recovery_owner(workspace: Path) -> str | None:
    """The address that the worker's own notes declare as its sole recovery owner."""
    head = notes_head(workspace / f"{workspace.name}-NOTES.md")
    owners = notes_values(head or "", OWNER_PREFIX)
    return owners[0] if len(owners) == 1 and OWNER.fullmatch(owners[0]) else None


def agy(workspace: Path) -> dict | None:
    """An agy worker's count from its own store, and its liveness from the process table,
    because Orca reports no live terminal for agy. Read on the worker's host. A second agy
    process in the folder, such as an Orca agent, leaves the worker not live."""
    try:
        session = launch_identity.read(workspace, "agy", own=False)["session_id"]
        count = context_meter.agy_count(Path.home() / context_meter.AGY_STORE, workspace, session)
        live = process_tree.agents("agy", str(workspace)) == 1
    except OSError, ValueError, KeyError, sqlite3.Error:
        return None
    return {"session": session, "compactions": count, "live": live}


def activity(workspace: Path, now: int) -> dict | None:
    """None when the workspace could not be read. A missing or foreign folder is unread too, and
    so is a companion repository's or a submodule's."""
    try:
        if not own_folder(workspace):
            return None
        notes = notes_stamp(workspace, now)
        work, removed = 0, hashlib.sha256()
        pending = repositories(workspace)
        while pending:
            repository = pending.pop()
            if not own_folder(repository):
                return None
            files, undated, nested = stamps(repository, now)
            pending += nested
            work = max(work, files)
            for name in undated:
                removed.update(os.fsencode(repository) + b"\0" + name + b"\0")
    except OSError, RuntimeError, ValueError, Unread:
        return None
    # A removal, a rename, a mode change or staged work leaves no time to read, so the watcher dates
    # a change of this set when it sees it.
    found = {"notesAt": notes, "workAt": work or None, "removed": removed.hexdigest()}
    if owner := recovery_owner(workspace):
        found["owner"] = owner
    # Only an agy worker's launch identity gives a count, so other workspaces keep their record.
    return found | ({"agy": count} if (count := agy(workspace)) else {})
