"""Delete one workspace tree, leaving what another worktree still owns."""

from collections.abc import Callable
import hashlib
import json
import os
from pathlib import Path
import re
import shlex
import shutil
import stat
import subprocess

from slopmeister.errors import SlopmeisterError
from slopmeister.session import git_environment

SCRATCH = ".slopmeister-tmp"
# Claude Code keeps a Git database of the files before each shell command to show its edits, in
# claude-<uid>/bash-edit-diff of the scratch, and checks this name before it deletes one.
CLAUDE_SCRATCH = re.compile(r"claude-\d+")
EDIT_SNAPSHOTS = "bash-edit-diff"
SNAPSHOT_NAME = re.compile(r"[0-9a-f-]+-\d+-[0-9a-f]{16}")
SHOWN_PATHS = 8
GITLINK = "160000"
# A commit that no remote-tracking ref reaches, from every local ref including the stash and
# from the reflogs, which still recover a commit that `git submodule update` left behind.
# A nested repository's monitor setting names a command, which inspection must never run.
GIT = ("git", "-c", "core.fsmonitor=false")
LOCAL_ONLY = ("rev-list", "--max-count=1", "--all", "--reflog", "--not", "--remotes", "--")
STAGED = ("diff", "--cached", "--name-only", "-z", "--no-ext-diff")
# Git runs a filter's clean command to compare a file, and a repository's own configuration may
# name any command. The operator's global and system filters stay trusted.
OWN_SCOPES = ("local", "worktree")
FILTER_COMMANDS = (".clean", ".process")


def listed(paths: list[str]) -> str:
    """The first paths a refusal names, so the operator sees what --force would lose."""
    shown = ", ".join(json.dumps(path) for path in sorted(paths)[:SHOWN_PATHS])
    return shown + (f" and {len(paths) - SHOWN_PATHS} more" if len(paths) > SHOWN_PATHS else "")


def own_filter(root: Path, *where: str) -> str:
    """The first clean or process filter that the repository's own configuration names."""
    items = git(root, *where, "config", "--list", "--show-scope", "-z").split("\0")
    for scope, entry in zip(items[::2], items[1::2], strict=False):
        key = entry.split("\n", 1)[0]
        if scope in OWN_SCOPES and key.startswith("filter.") and key.endswith(FILTER_COMMANDS):
            return key
    return ""


def remove_tree(root: Path) -> None:
    """Delete root. Only directories inside it become writable, and no symlink is followed."""

    def retry(function: Callable[..., object], path: str, error: BaseException) -> None:
        if not isinstance(error, PermissionError) or function not in (os.unlink, os.rmdir):
            raise error
        parent = Path(path).parent
        if not parent.is_relative_to(root):
            raise error
        mode = parent.lstat().st_mode
        if not stat.S_ISDIR(mode):
            raise error
        # Removing a read-only cache file requires write permission on its directory.
        parent.chmod(mode | stat.S_IWUSR | stat.S_IXUSR, follow_symlinks=False)
        function(path)

    shutil.rmtree(root, onexc=retry)


def edit_snapshot(folder: Path, path: Path) -> bool:
    """Whether folder is one of Claude Code's edit snapshot databases in workspace path, which
    serve no checkout and which Claude Code itself deletes."""
    parts = folder.relative_to(path).parts
    return (
        len(parts) == 4
        and parts[0] == SCRATCH
        and CLAUDE_SCRATCH.fullmatch(parts[1]) is not None
        and parts[2] == EDIT_SNAPSHOTS
        and SNAPSHOT_NAME.fullmatch(parts[3]) is not None
    )


def in_venv(here: Path, path: Path) -> bool:
    """Whether here lies in a Python virtual environment inside workspace path."""
    folders = (here, *here.parents)
    inside = (f for f in folders if f != path and f.is_relative_to(path))
    return any((f / "pyvenv.cfg").is_file() for f in inside)


def git(root: Path, *args: str) -> str:
    result = subprocess.run(
        [*GIT, "-C", str(root), *args],
        env=git_environment.child(),
        capture_output=True,
        timeout=30,
    )
    if result.returncode:
        raise SlopmeisterError(os.fsdecode(result.stderr).strip() or "Git inspection failed")
    # Text mode would turn a carriage return in a tracked name into a newline. A name need
    # not be UTF-8 either, and fsdecode's escape maps it back to its file.
    return os.fsdecode(result.stdout)


def clean(path: Path, repo: Path, force: bool, *, allow_missing: bool = False) -> None:
    if (path / ".git").is_symlink() or not (path / ".git").is_file():
        repair = shlex.join(["git", "-C", str(repo), "worktree", "repair"])
        raise SlopmeisterError(f"registered worktree has no valid Git link; repair with: {repair}")
    if Path(git(path, "rev-parse", "--show-toplevel").strip()).resolve() != path:
        raise SlopmeisterError("Git link does not identify the selected worktree, refusing")
    common = git(path, "rev-parse", "--path-format=absolute", "--git-common-dir").strip()
    if Path(common).resolve() != repo / ".git":
        raise SlopmeisterError("Git link does not belong to the owning repository, refusing")
    metadata = Path(git(path, "rev-parse", "--absolute-git-dir").strip())
    if (metadata / "locked").exists():
        raise SlopmeisterError("locked worktree, unlock it before workspace removal")
    if not git(path, "branch", "--show-current").strip() and not force:
        raise SlopmeisterError("detached HEAD may lose commits, pass --force to confirm deletion")
    if not force and (changed := tracked_changes(path, allow_missing=allow_missing)):
        names = listed(changed)
        raise SlopmeisterError(f"uncommitted work: {names}; pass --force to confirm deletion")


def tracked_changes(path: Path, *, allow_missing: bool = False) -> list[str]:
    """Uncommitted tracked work, also where an index flag or a submodule's ignore setting hides
    it from Git status."""
    metadata = Path(git(path, "rev-parse", "--absolute-git-dir").strip())
    saved = delivery(metadata / "slopmeister-config/state.json")
    return _changes(path, *saved, path, allow_missing=allow_missing) + local_only(
        metadata, whole=True
    )


def _changes(
    path: Path, roots: list[str], files: dict, top: Path, *, allow_missing: bool = False
) -> list[str]:
    """A parent's status sees neither an index flag inside a submodule nor an edit that a
    submodule's own ignore setting hides in its child, so each initialized level checks itself.
    Removal of workspace top deletes each submodule database inside it, and tracked_changes
    checks each one in the workspace's Git metadata."""
    if filtered := own_filter(path):
        raise SlopmeisterError(
            f"{path} names Git filter {filtered}, which removal never runs; "
            "pass --force to confirm deletion"
        )
    changed = unlinked_submodules(path)
    for entry in filter(None, git(path, "ls-files", "-s", "-z").split("\0")):
        mode, name = entry.split(" ", 1)[0], entry.split("\t", 1)[1]
        inner = path / name
        if mode != GITLINK or inner.is_symlink() or not (inner / ".git").exists():
            continue
        changed += [
            f"{name}/{item}" for item in _changes(inner, [], {}, top, allow_missing=allow_missing)
        ]
        if (database := submodule_database(inner)) and database.is_relative_to(top):
            changed += local_only(database, name)
    # Status enters each initialized submodule, so it runs only after each level checked its
    # own filters above. Without optional locks it writes no index, whose write would run a
    # nested repository's post-index-change hook.
    ignore = "--ignore-submodules=dirty" if allow_missing else "--ignore-submodules=untracked"
    output = git(
        path, "--no-optional-locks", "status", "--porcelain", "-z", "--no-renames", "-uno", ignore
    )
    return (
        status_entries(path, output, allow_missing)
        + hidden_changes(path, roots, files, allow_missing=allow_missing)
        + changed
    )


def status_entries(checkout: Path, output: str, allow_missing: bool) -> list[str]:
    entries = [entry for entry in output.split("\0") if entry]
    if allow_missing:
        entries = [
            entry
            for entry in entries
            if not (entry.startswith(" D ") and not _present(checkout / entry[3:]))
        ]
    return [entry[3:] for entry in entries]


def unlinked_submodules(checkout: Path, *where: str) -> list[str]:
    """Git skips a submodule folder that lost its Git link, so its files go unchecked. An empty,
    uninitialized folder holds nothing."""
    listing = git(checkout, *where, "ls-files", "--stage", "-z")
    entries = (entry.split("\t", 1) for entry in listing.split("\0") if "\t" in entry)
    return [name for mode, name in entries if mode.startswith(GITLINK) and _held(checkout / name)]


def _held(inner: Path) -> bool:
    folder = inner.is_dir() and not inner.is_symlink()
    return folder and not (inner / ".git").exists() and any(inner.iterdir())


def local_only(
    root: Path, label: str = "", submodules: bool = False, *, whole: bool = False
) -> list[str]:
    """Removal deletes every submodule Git database under root, also one whose submodule was
    deinitialized, so staged work or a commit that only a local branch, tag or stash there holds
    needs --force. With submodules, the database at root itself is not checked, and whole is as
    for databases."""
    found = []
    for here in databases(root, whole=whole):
        if submodules and here == root:
            continue
        # A deinitialized submodule's folder is gone, so its configured worktree is not entered.
        where = (here, "--git-dir=.", "--work-tree=.")
        try:
            held = git(*where, *LOCAL_ONLY) or git(*where, *STAGED)
        except SlopmeisterError as error:
            raise SlopmeisterError(
                f"submodule Git database {here} is unreadable: {error}"
            ) from None
        if held:
            parts = [part for part in here.relative_to(root).parts if part != "modules"]
            found.append("/".join([label, *parts] if label else parts))
    return found


def databases(root: Path, *, whole: bool = False) -> list[Path]:
    """The Git database at root, if root is one, and each submodule database under it. With
    whole, root is Git metadata that removal deletes, and every database in it counts, also one
    a deinitialized submodule left outside the modules folder."""
    found = []
    for directory, names, files in os.walk(root):
        here = Path(directory)
        # Without a readable HEAD, a Git index or a ref, such as a stash, can still hold the only
        # copy of work, and a worktree registration can name a checkout outside.
        found_here = "HEAD" in files or "worktrees" in names or git_index(here / "index")
        database = "objects" in names and (found_here or named_refs(here))
        if database:
            found.append(here)
        # The whole metadata counts, also a database nested inside another one or in an ordinary
        # folder named objects, so only a found database's object store is skipped.
        if whole:
            names[:] = [name for name in names if not (database and name == "objects")]
        elif database or here == root:
            names[:] = ["modules"] if "modules" in names else []
    return found


def named_refs(database: Path) -> bool:
    """Whether a database that Git cannot read still names a ref, loose or packed."""
    packed = database / "packed-refs"
    readable = packed.is_file() and not packed.is_symlink()
    lines = packed.read_text(errors="replace").splitlines() if readable else []
    if any(line and line[0] not in "#^" for line in lines):
        return True
    return any(ref.is_file() for ref in (database / "refs").rglob("*"))


def git_index(path: Path) -> bool:
    """Whether path is a regular file that starts with the Git index signature."""
    if path.is_symlink() or not path.is_file():
        return False
    with path.open("rb") as handle:
        return handle.read(4) == b"DIRC"


def delivery(state: Path) -> tuple[list[str], dict]:
    """The launcher's delivered roots and the files it recorded there.

    A missing or unreadable record exempts nothing, so removal asks for --force instead."""
    try:
        descriptor = os.open(state, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK | os.O_CLOEXEC)
        with os.fdopen(descriptor) as stream:
            if not stat.S_ISREG(os.fstat(stream.fileno()).st_mode):
                return [], {}
            saved = json.load(stream)
            roots, files = saved.get("roots", []), saved.get("files", {})
    except OSError, ValueError, AttributeError:
        return [], {}
    if not isinstance(roots, list) or not isinstance(files, dict):
        return [], {}
    return [root for root in roots if isinstance(root, str) and root], files


def submodule_database(folder: Path) -> Path | None:
    """The database of a submodule folder, its .git folder or where its .git link points."""
    link = folder / ".git"
    if folder.is_symlink():
        return None
    if link.is_dir():
        return link.resolve()
    value = link.read_text(errors="replace").strip() if link.is_file() else ""
    target = value.removeprefix("gitdir: ")
    return (folder / target).resolve() if target != value else None


def hidden_changes(
    path: Path, roots: list[str], files: dict, *, allow_missing: bool = False
) -> list[str]:
    """Git status skips tracked files flagged assume-unchanged or skip-worktree, so compare
    each such file with its index entry. Under a delivered root, the launcher's skip-worktree
    file may instead match what it recorded, or be absent where it recorded nothing."""
    modes = git(path, "config", "--type=bool", "--default=true", "core.fileMode").strip() == "true"
    sparse = git(path, "config", "--type=bool", "--default=false", "core.sparseCheckout")
    index = git(path, "ls-files", "-v", "-s", "-z")
    entries = [
        entry.replace("\t", " ", 1).split(" ", 4) for entry in filter(None, index.split("\0"))
    ]
    absent = {name for *_, name in entries if not _present(path / name)}
    excluded = _outside_cone(path, absent) if sparse.strip() == "true" else set()
    changed = []
    for flags, mode, blob, _, name in entries:
        skip, target = flags == "S", path / name
        if not (skip or flags.islower()):
            continue
        # Sparse checkout leaves every path outside its patterns absent and flagged skip-worktree,
        # which Git shows lowercase when the file is also flagged assume-unchanged.
        if flags in ("S", "s") and name in excluded:
            continue
        if allow_missing and name in absent:
            continue
        delivered = skip and any(name == root or name.startswith(root + "/") for root in roots)
        if delivered and (
            (name in absent and name not in files) or _recorded(target, files.get(name))
        ):
            continue
        if _differs(path, name, mode, blob, modes):
            changed.append(name)
    return sorted(changed)


def _present(target: Path) -> bool:
    return target.is_symlink() or target.exists()


def _outside_cone(path: Path, absent: set[str]) -> set[str]:
    """An absent path inside the sparse patterns, such as the source of a rename, is still a
    change. Only a path the patterns leave out is absent by design."""
    if not absent:
        return set()
    names = b"".join(os.fsencode(name) + b"\0" for name in sorted(absent))
    inside = git_input(path, names, "sparse-checkout", "check-rules", "-z").split(b"\0")
    return absent - {os.fsdecode(name) for name in inside}


def _submodule_moved(target: Path, commit: str) -> bool:
    """A flagged submodule entry is a commit, and _changes checks the files inside it. A deleted
    folder, or a file or link in its place, is a change that Git status does not show."""
    if target.is_symlink() or not target.is_dir():
        return True
    return (target / ".git").exists() and git(target, "rev-parse", "HEAD").strip() != commit


def _recorded(target: Path, saved: object) -> bool:
    """The file still holds the digest and mode the launcher recorded at delivery. A delivered
    folder, such as skills over a tracked link, has no digest, so only its mode is recorded."""
    if target.is_symlink() or not target.exists() or not isinstance(saved, list):
        return False
    mode = stat.S_IMODE(target.stat().st_mode)
    if target.is_dir():
        return saved == [None, mode]
    if not target.is_file():
        return False
    return saved == [hashlib.sha256(target.read_bytes()).hexdigest(), mode]


def _differs(root: Path, name: str, mode: str, blob: str, modes: bool) -> bool:
    """Git tracks the executable bit where core.fileMode is on, so that change counts too."""
    target, link = root / name, mode == "120000"
    if mode == GITLINK:
        return _submodule_moved(target, blob)
    if link != target.is_symlink() or not (link or target.is_file()):
        return True
    if modes and not link and (mode == "100755") != bool(target.stat().st_mode & stat.S_IXUSR):
        return True
    if link:
        data, args = os.fsencode(os.readlink(target)), ("--no-filters",)
    else:
        data, args = target.read_bytes(), (f"--path={name}",)
    return git_input(root, data, "hash-object", "--stdin", *args).decode().strip() != blob


def git_input(root: Path, data: bytes, *args: str) -> bytes:
    result = subprocess.run(
        [*GIT, "-C", str(root), *args],
        env=git_environment.child(),
        input=data,
        capture_output=True,
        timeout=30,
    )
    if result.returncode:
        raise SlopmeisterError(
            result.stderr.decode(errors="replace").strip() or "Git inspection failed"
        )
    return result.stdout
