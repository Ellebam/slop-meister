#!/usr/bin/env python3
"""Verify fixed session configuration before automated shipping."""

from collections.abc import Sequence
from dataclasses import dataclass
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import stat
import subprocess
import sys
from typing import Never

from slopmeister.session import git_environment


def entry() -> Path:
    """The delivered entry in the state directory, the path the deliver helper invokes."""
    return Path(sys.argv[0]).resolve()


GIT_TIMEOUT_SECONDS = 30
VERSION = 3
ROOTS = (
    "AGENTS.md",
    "CLAUDE.md",
    "AGENTS.override.md",
    "CLAUDE.local.md",
    ".claude",
    ".codex",
    ".agents",
    ".mcp.json",
)
DIRECTORIES = (".claude/skills", ".claude/agents", ".claude/commands", ".agents/skills")
# Claude Code writes these at runtime, and none is loaded as instructions or skills.
LOCAL_SETTINGS = Path(".claude/settings.local.json")
SCHEDULER_LOCK = Path(".claude/scheduled_tasks.lock")
CLAUDE_WRITES = Path(".claude/.cc-writes")
SKIPPED_RUNTIME = frozenset((LOCAL_SETTINGS.as_posix(), SCHEDULER_LOCK.as_posix()))
CLAUDE_WRITES_POSIX = CLAUDE_WRITES.as_posix()
# Private copies of the delivered files, named by their sha256, so a restore never trusts the tree.
DELIVERED = "delivered"
BLOB_MODES = {"120000": None, "100644": False, "100755": True}


def refuse(message: str) -> Never:
    raise ValueError(message)


def safe_path(path: Path) -> None:
    for ancestor in reversed((path, *path.parents)):
        if ancestor.is_symlink():
            refuse("symlinked configuration path: " + str(ancestor))


def _record_entry(
    path: Path, rel_posix: str, mode: int, result: dict, stack: list[tuple[Path, str]]
) -> None:
    if stat.S_ISLNK(mode):
        refuse("symlinked configuration path: " + str(path))
    if rel_posix == CLAUDE_WRITES_POSIX and not stat.S_ISDIR(mode):
        refuse("Claude Code runtime path is not a directory: " + str(path))
    inside_writes = rel_posix == CLAUDE_WRITES_POSIX or rel_posix.startswith(
        CLAUDE_WRITES_POSIX + "/"
    )
    if stat.S_ISDIR(mode):
        if not inside_writes:
            result[rel_posix] = [None, stat.S_IMODE(mode)]
        stack.append((path, rel_posix))
    elif not inside_writes:
        if not stat.S_ISREG(mode):
            refuse("configuration is not a regular file or directory: " + str(path))
        result[rel_posix] = [_sha256(path), stat.S_IMODE(mode)]


def _scan_directory(
    directory: Path, prefix: str, skip: frozenset[str], result: dict, stack: list[tuple[Path, str]]
) -> None:
    with os.scandir(directory) as entries:
        for entry in entries:
            rel_posix = f"{prefix}/{entry.name}"
            if rel_posix in SKIPPED_RUNTIME or (skip and rel_posix in skip):
                continue
            mode = entry.stat(follow_symlinks=False).st_mode
            _record_entry(Path(entry.path), rel_posix, mode, result, stack)


def _walk_directory(stack: list[tuple[Path, str]], skip: frozenset[str], result: dict) -> None:
    while stack:
        directory, prefix = stack.pop()
        _scan_directory(directory, prefix, skip, result, stack)


def snapshot(repo: Path, roots: list[str], skip: frozenset[str] = frozenset()) -> dict:
    result: dict = {}
    stack: list[tuple[Path, str]] = []
    for relative in roots:
        rel_path = Path(relative)
        rel_posix = rel_path.as_posix()
        if rel_posix in SKIPPED_RUNTIME or (
            skip and any(p.as_posix() in skip for p in (rel_path, *rel_path.parents))
        ):
            continue
        root = repo / rel_path
        safe_path(root.parent)
        try:
            mode = os.lstat(root).st_mode
        except FileNotFoundError:
            continue
        _record_entry(root, rel_posix, mode, result, stack)
    _walk_directory(stack, skip, result)
    return result


@dataclass(frozen=True)
class Restore:
    """The snapshot after the restore and the paths it replaces, removes and writes."""

    expected: dict
    paths: tuple[str, ...] = ()
    folders: tuple[str, ...] = ()
    writes: tuple[str, ...] = ()


def _git(repo: Path, *args: str, data: bytes | None = None, optional: bool = False) -> bytes:
    if name := git_environment.redirect():
        refuse("delivery verification refuses Git context override " + name)
    result = subprocess.run(
        ["git", "-C", str(repo), *args],
        input=data,
        capture_output=True,
        env=git_environment.child(),
        timeout=GIT_TIMEOUT_SECONDS,
    )
    if result.returncode:
        if optional:
            return b""
        refuse(f"git {args[0]} failed: " + result.stderr.decode(errors="replace").strip())
    return result.stdout


def _entries(output: bytes, blob: int, stage: bool = False) -> dict[str, tuple[str, str]]:
    found = {}
    for record in filter(None, output.split(b"\0")):
        fields, path = record.split(b"\t", 1)
        parts = fields.decode().split()
        if not stage or parts[2] == "0":
            found[os.fsdecode(path)] = (parts[0], parts[blob])
    return found


def _committed(repo: Path, roots: list[str]) -> dict[str, tuple[str, str]]:
    """Entries under the roots that HEAD and the index hold alike, never staged session work."""
    specs = [":(literal)" + root for root in roots]
    listed = _git(repo, "ls-tree", "-r", "-z", "--full-tree", "HEAD", "--", *specs, optional=True)
    if not listed:
        if not _git(repo, "rev-parse", "--revs-only", "HEAD^{commit}").strip():
            return {}
        listed = _git(repo, "ls-tree", "-r", "-z", "--full-tree", "HEAD", "--", *specs)
    head = _entries(listed, 2)
    if not head:
        return {}
    index = _entries(_git(repo, "ls-files", "-s", "-z", "--", *specs), 1, stage=True)
    return {path: entry for path, entry in head.items() if index.get(path) == entry}


def _written(path: Path, mode: str, blob: str, object_format: str) -> bool:
    """Whether the worktree path is exactly the committed blob, as Git writes it on checkout."""
    safe_path(path.parent)
    if mode not in BLOB_MODES or path.is_symlink() != (BLOB_MODES[mode] is None):
        return False
    if path.is_symlink():
        data = os.fsencode(os.readlink(path))
    elif not path.is_file() or bool(path.stat().st_mode & stat.S_IXUSR) != BLOB_MODES[mode]:
        return False
    else:
        data = path.read_bytes()
    return hashlib.new(object_format, b"blob %d\0" % len(data) + data).hexdigest() == blob


def _removable(repo: Path, path: str, paths: set[str], saved: dict) -> str | None:
    """The highest folder above a Git-written path that the record lacks and that holds only
    Git-written paths."""
    highest = None
    for parent in Path(path).parents[:-1]:
        folder = repo / parent
        if parent.as_posix() in saved or any(
            not (inner.is_dir() and not inner.is_symlink())
            and inner.relative_to(repo).as_posix() not in paths
            for inner in folder.rglob("*")
        ):
            break
        highest = parent.as_posix()
    return highest


def plan_restore(repo: Path, state: dict, state_dir: Path, roots: list[str]) -> Restore:
    """Find the tracked entries Git wrote over the delivered roots after launch, and refuse
    what the launch would not have replaced."""
    if state["directory"]:
        return Restore(snapshot(repo, roots))
    saved = state["files"]
    committed = _committed(repo, roots)
    if not committed:
        return Restore(snapshot(repo, roots))
    object_format = _git(repo, "rev-parse", "--show-object-format").decode().strip()
    paths = set()
    for path, (mode, blob) in committed.items():
        target = repo / path
        if not _written(target, mode, blob, object_format):
            continue
        if target.is_symlink() and not target.resolve().is_relative_to(repo.resolve()):
            refuse("tracked symbolic link points outside the repository: " + path)
        current = snapshot(repo, [path]) if not target.is_symlink() else {}
        if current and current.get(path) == saved.get(path):
            continue
        paths.add(path)
    folders = {folder for path in paths if (folder := _removable(repo, path, paths, saved))}
    writes = sorted(
        (
            saved_path
            for saved_path in saved
            if any(saved_path == path or saved_path.startswith(path + "/") for path in paths)
        ),
        key=lambda saved_path: saved_path.split("/"),
    )
    for saved_path in writes:
        digest = saved[saved_path][0]
        copy = state_dir / DELIVERED / str(digest)
        if digest and (not copy.is_file() or _sha256(copy) != digest):
            refuse("no private copy of the delivered file " + json.dumps(saved_path))
    expected = snapshot(repo, roots, frozenset(paths | folders))
    expected.update({saved_path: saved[saved_path] for saved_path in writes})
    return Restore(expected, tuple(sorted(paths)), tuple(sorted(folders)), tuple(writes))


def _sha256(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def keep_copies(repo: Path, state_dir: Path, files: dict) -> None:
    """Keep a private copy of each verified delivered file that the store lacks."""
    store = state_dir / DELIVERED
    store.mkdir(mode=0o700, exist_ok=True)
    verified: set[str] = set()
    for path, (digest, _mode) in files.items():
        if digest is None or digest in verified:
            continue
        source = repo / path
        if source.is_symlink() or not source.is_file():
            continue
        copy = store / str(digest)
        if copy.is_file() and _sha256(copy) == digest:
            verified.add(digest)
            continue
        data = source.read_bytes()
        if hashlib.sha256(data).hexdigest() == digest:
            partial = copy.with_name(f"{digest}.{os.getpid()}")
            partial.write_bytes(data)
            partial.chmod(0o600)
            partial.replace(copy)
            verified.add(digest)


def _replace(repo: Path, state_dir: Path, restore: Restore, saved: dict) -> None:
    for path in restore.paths:
        (repo / path).unlink()
    for folder in restore.folders:
        shutil.rmtree(repo / folder)
    folders = []
    for path in restore.writes:
        digest, mode = saved[path]
        target = repo / path
        if digest is None:
            target.mkdir(mode=0o700, exist_ok=True)
            folders.append((target, mode))
        else:
            target.write_bytes((state_dir / DELIVERED / digest).read_bytes())
            target.chmod(mode)
    # Folders take their saved mode last, because a locked folder takes no new files.
    for target, mode in reversed(folders):
        target.chmod(mode)


def apply_restore(repo: Path, state_dir: Path, restore: Restore, state: dict) -> None:
    """Put the launch's copies back over what Git wrote, after every check has passed."""
    if state["directory"]:
        return
    # Copies and index flags come first, so their failure leaves the workspace unchanged.
    keep_copies(repo, state_dir, state["files"])
    if restore.paths:
        listed = b"".join(os.fsencode(path) + b"\0" for path in restore.paths)
        _git(repo, "update-index", "--skip-worktree", "-z", "--stdin", data=listed)
        _replace(repo, state_dir, restore, state["files"])
        print("restored the delivered configuration over " + ", ".join(restore.paths))


def missing_directories(repo: Path, restore: Restore | None) -> bool:
    """Whether a native folder is absent after the restore, which writes the saved folders."""
    writes = restore.writes if restore else ()
    return any(not (repo / path).is_dir() and path not in writes for path in DIRECTORIES)


def compare(current: dict, saved: dict) -> None:
    changed = sorted(
        path
        for path in {*current, *saved}
        if path not in current or path not in saved or current[path] != saved[path]
    )
    if changed:
        names = ", ".join(json.dumps(path) for path in changed)
        refuse("saved session configuration has changed or is incomplete: " + names)


def _check_identity(state: dict, repo: Path) -> None:
    required = (
        state["version"] == VERSION
        and state["worktree"] == str(repo)
        and state["commit"] in ("allow", "deny")
        and isinstance(state["grants"], list)
    )
    if not required:
        refuse("saved configuration identity or permission disagrees with this launch")
    if state.get("shipping", "deny") not in ("allow", "deny"):
        refuse("saved shipping permission is invalid")
    if state.get("proof_owner"):
        refuse("a proof session never ships, whoever orders it")
    roots = state.get("roots")
    unsafe = not isinstance(roots, list) or not set(ROOTS).issubset(roots)
    unsafe = unsafe or any(
        not isinstance(path, str)
        or path.startswith("/")
        or any(part in ("", ".", "..") for part in path.split("/"))
        for path in roots
    )
    if unsafe:
        refuse("saved configuration roots are incomplete or unsafe")


def _check_delivery_isolation(repo: Path, state: dict) -> None:
    state_dir = entry().parent
    if not re.fullmatch(r"[0-9a-f]{40}|[0-9a-f]{64}", state["baseline"]):
        refuse("saved repository baseline is invalid")
    if name := git_environment.redirect():
        refuse("delivery verification refuses Git context override " + name)
    result = subprocess.run(
        ["git", "-C", str(repo), "config", "--get", "core.excludesFile"],
        capture_output=True,
        text=True,
        env=git_environment.child(),
        timeout=GIT_TIMEOUT_SECONDS,
    )
    expected = os.path.relpath((state_dir / "exclude").resolve(), repo.resolve())
    if result.returncode or result.stdout.strip() != expected:
        refuse("saved delivery exclusion is not wired to this worktree")
    if hashlib.sha256((state_dir / "exclude").read_bytes()).hexdigest() != state["exclude_sha256"]:
        refuse("saved ignore rules have changed")


def verify_shipping(state: dict, restore: bool = False) -> None:
    repo = Path(state["worktree"])
    _check_identity(state, repo)
    roots = [path for path in state["roots"] if path != state["allocation"]]
    # Only the deliver helper restores, so the CI rerun helper verifies without writing.
    planned = plan_restore(repo, state, entry().parent, roots) if restore else None
    compare(planned.expected if planned else snapshot(repo, roots), state["files"])
    if missing_directories(repo, planned):
        refuse("saved configuration lacks a required native directory")
    if hashlib.sha256(entry().read_bytes()).hexdigest() != state["helper_sha256"]:
        refuse("saved configuration helper has changed")
    if not state["directory"]:
        _check_delivery_isolation(repo, state)
    if planned:
        apply_restore(repo, entry().parent, planned, state)
    print("Slopmeister configuration verified")


def main(argv: Sequence[str]) -> int:
    try:
        if argv in (["--verify-shipping"], ["--verify-shipping", "--restore"]):
            state = json.loads((entry().parent / "state.json").read_text())
            verify_shipping(state, restore="--restore" in argv)
            return 0
        refuse("invalid delivered configuration helper operation")
    except (ValueError, OSError, KeyError, TypeError, subprocess.TimeoutExpired) as error:
        message = (
            "config-install: "
            + str(error)
            + "; preserve this workspace and report the refusal to the operator"
        )
        print(message, file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
