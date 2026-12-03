"""Check and remove the companion repositories of a workspace before the primary goes."""

from pathlib import Path
import shlex
import subprocess

from slopmeister import nested_repositories, removal
from slopmeister.errors import SlopmeisterError
from slopmeister.session import repositories as saved
from slopmeister.slots import allocation, claimed, leftover
from slopmeister.threads import occupants


def _unregistered(row: dict) -> bool:
    """Git keeps no record and no live link for this companion, so repair cannot restore it. The
    inventory read names the recorded Git directory, so discovery never reads an enclosing one."""
    child, link = Path(row["worktree"]), Path(row["worktree"]) / ".git"
    if "common" not in row or child.is_symlink() or link.is_symlink():
        return False
    if link.exists():
        value = link.read_text().rstrip("\r\n") if link.is_file() else ""
        if not value.startswith("gitdir: ") or (child / value.removeprefix("gitdir: ")).exists():
            return False
    common = f"--git-dir={row['common']}"
    listed = removal.git(Path(row["repository"]), common, "worktree", "list", "--porcelain", "-z")
    places = [
        item.removeprefix("worktree ") for item in listed.split("\0") if item[:9] == "worktree "
    ]
    return all(Path(place).resolve() != child.resolve() for place in places)


def _companions(path: Path, force: bool) -> tuple[list[dict], frozenset[Path]]:
    """Removal takes a nested worktree as this session's own when its own launcher state names
    this session, so a branch the session switched to never strands it. Any other nested
    worktree is left to the nested scan, which refuses it. The recorded companions that Git no
    longer lists follow, confirmed by --force."""
    root = path / saved.DIRECTORY
    if not saved.state_path(path).is_file() or root.is_symlink() or not root.is_dir():
        return [], frozenset()
    rows = []
    for child in sorted(root.iterdir()):
        if child.is_symlink() or not (child / ".git").is_file():
            continue
        try:
            member = saved.read(child)
            if member.get("session") == str(path):
                rows.append(saved.record(child, member))
        except OSError, ValueError, KeyError, subprocess.SubprocessError:
            continue
    return rows, _confirm_recorded(path, {row["worktree"] for row in rows}, force)


def _confirm_recorded(path: Path, found: set[str], force: bool) -> frozenset[Path]:
    pruned = set()
    for row in saved.read(path).get("repositories", [])[1:]:
        if row["worktree"] in found:
            continue
        if not _unregistered(row):
            # A recorded member without a valid link may still hold a lock or unsaved work.
            repair = shlex.join(["git", "-C", row["repository"], "worktree", "repair"])
            raise SlopmeisterError(
                f"recorded companion {row['worktree']} no longer names this session; "
                f"repair with: {repair}"
            )
        if not force:
            raise SlopmeisterError(
                f"recorded companion {row['worktree']} is no longer a Git worktree and its files "
                "cannot be checked; pass --force to confirm deletion"
            )
        pruned.add(Path(row["worktree"]))
    return frozenset(pruned)


def check_companions(path: Path, force: bool) -> tuple[frozenset[Path], frozenset[Path]]:
    """The checked companions and the recorded ones Git no longer lists, for the nested walk."""
    children, pruned = _companions(path, force)
    for row in children:
        child, repo = Path(row["worktree"]), Path(row["repository"])
        if saved.read(child).get("allocation") or (child / allocation.ALLOCATION).exists():
            raise SlopmeisterError("companion has a separate slot; preserve it for its owner")
        claimed.refuse(child, row["plot"], repo)
        removal.clean(child, repo, force)
        if any(process.inside for process in occupants.census(str(child))):
            raise SlopmeisterError(f"a worker still occupies {child}, refusing")
        nested_repositories.nested(child, force=force)
    return frozenset(Path(row["worktree"]) for row in children), pruned


def remove_companions(path: Path, force: bool) -> None:
    children, _ = _companions(path, force)
    if not children:
        return
    state = saved.read(path)
    for row in reversed(children):
        child, repo = Path(row["worktree"]), Path(row["repository"])
        leftover.remove(child, "retry removal of the primary workspace", repo)
        if "repositories" in state:
            state["repositories"] = [
                member for member in state["repositories"] if member["worktree"] != str(child)
            ]
            saved.save(saved.state_path(path), state)
        print(f"companion removed: {child}; branch kept")
