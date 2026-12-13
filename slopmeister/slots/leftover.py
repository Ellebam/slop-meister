"""Release a slot whose worktree Git no longer knows, and remove what Git could not delete."""

from pathlib import Path
import shlex
import sys

from slopmeister.errors import SlopmeisterError
from slopmeister.launch import kickoff, terminal
from slopmeister.launch.model import Launch
from slopmeister.removal import remove_tree
from slopmeister.slots import allocation


def found(worktree: Path) -> bool:
    """A directory Git let go of, neither its Git link nor its allocation is left."""
    names = (".git", allocation.ALLOCATION)
    return worktree.is_dir() and not any((worktree / name).exists() for name in names)


def numbered(worktree: Path, target: str, wanted: str) -> int:
    """The slot an explicit number releases once no live worktree can identify it."""
    if not wanted.isdigit() or not 1 <= int(wanted) <= 99 or len(wanted) > 2:
        raise SlopmeisterError(f"--slot must be a slot number, got '{wanted}'")
    number, root = int(wanted), worktree.parent.parent
    key = target, number
    holder = next((item for item in allocation.live(root) if (item.target, item.slot) == key), None)
    if holder:
        raise SlopmeisterError(f"slot {number} is live as '{holder.name}', refusing")
    identity = allocation.state_path() / f"{target}-slot{number}" / allocation.ALLOCATION
    if identity.parent.is_symlink() or identity.is_symlink():
        raise SlopmeisterError(f"residual allocation {identity} is a symlink, refusing")
    if identity.is_file():
        item = allocation.read(identity)
        if (item.target, item.slot, item.name) != (target, number, worktree.name):
            raise SlopmeisterError(
                f"the residual allocation names {item.target}-slot{item.slot} for '{item.name}', "
                f"not {target}-slot{number} for '{worktree.name}', refusing"
            )
    return number


def command(worktree: Path, target: str, number: int) -> str:
    root = str(worktree.parent.parent)
    return shlex.join(["task", "slot:down", "--", root, target, worktree.name]) + (
        f" --slot {number} --force"
    )


def confirm(force: bool, rerun: str) -> None:
    """Git cannot report unsaved work in a leftover, so its deletion is always confirmed."""
    if not force:
        raise SlopmeisterError(
            f"the leftover directory cannot be checked for unsaved work, to delete it run: {rerun}"
        )


def _held(worktree: Path, root: Path) -> bool:
    """The owning inventory remains authoritative when the workspace loses its Git link."""
    probe = ["git", "-C", str(root), "worktree", "list", "--porcelain", "-z"]
    result = allocation.run(probe, capture=True)
    for record in result.stdout.split("\0\0"):
        rows = record.split("\0")
        location = next((row[9:] for row in rows if row.startswith("worktree ")), None)
        if location is not None and Path(location).resolve() == worktree.resolve():
            locked = any(row.startswith("locked") for row in rows)
            prunable = any(row.startswith("prunable") for row in rows)
            return locked or not prunable
    return False


def remove(worktree: Path, rerun: str, root: Path | None = None) -> None:
    kept = "Its slot stays claimed. " if root is None else ""
    root = root or worktree.parent.parent
    argv = ["git", "-C", str(root), "worktree", "remove", "--force"]
    result = allocation.run(
        [*argv, str(worktree)], capture=True, ok=False, timeout=allocation.REMOVE_TIMEOUT
    )
    # Git may refuse, a locked worktree for one. Only what it unregistered is deleted.
    if result.returncode and _held(worktree, root):
        raise SlopmeisterError(result.stderr.strip() or "git failed")
    try:
        remove_tree(worktree)
    except FileNotFoundError:
        return
    except OSError as error:
        raise SlopmeisterError(
            f"{worktree} is not fully removed, {error}. {kept}Fix the cause, then run: {rerun}"
        ) from error


def forget(worktree: Path, root: Path, repo_id: str) -> bool:
    """Orca keeps a removed worktree that a tab opened and forgets only one Git lists, so an
    empty detached checkout stands in for it. Git refuses a path that exists or that it still
    lists, which keeps every live worktree out of reach and leaves every branch alone."""
    git = ["git", "-C", str(root), "worktree"]
    add = [*git, "add", "-q", "--detach", "--no-checkout", str(worktree), "HEAD"]
    if allocation.run(add, capture=True, ok=False).returncode:
        return False
    try:
        return terminal.forget(f"{repo_id}::{worktree}")
    finally:
        # Also when Orca's failed removal deleted only the directory, Git forgets a missing one.
        allocation.run([*git, "remove", "--force", str(worktree)], capture=True, ok=False)


def forget_removed(worktree: Path, root: Path) -> None:
    """Orca is a view, so a removal it cannot follow still succeeds."""
    listed = terminal.repos()
    if listed is not None and str(root) not in listed:
        return
    if listed is None or not forget(worktree, root, listed[str(root)]):
        print(f"orca: {worktree} stays in Orca's sidebar, run: task orca:forget", file=sys.stderr)


def forget_inbox(worktree: Path) -> None:
    """State files are named by task alone, so another repository's worker can own this one."""
    saved = Launch("", worktree.name, "")
    try:
        owner = saved.run_file.exists() and kickoff._workspace(saved.command_file)
        # A failed takeover leaves an inbox older than the command, perhaps another repository's.
        taken = owner and saved.run_file.stat().st_mtime >= saved.command_file.stat().st_mtime
        if taken and Path(owner).resolve() == worktree.resolve():
            saved.run_file.unlink()
    except (OSError, ValueError) as error:
        print(f"saved inbox kept: {saved.run_file}: {error}", file=sys.stderr)
