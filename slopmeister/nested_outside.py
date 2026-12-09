"""Worktrees and checkouts that a nested Git database serves outside the removed workspace."""

from pathlib import Path
import stat

from slopmeister.errors import SlopmeisterError
from slopmeister.removal import databases, git


def configured(common: Path) -> list[Path]:
    """The checkouts that core.worktree names in a database's config files. The setting may sit in
    config.worktree, so both files count whether or not Git reads it."""
    found = []
    for name in ("config", "config.worktree"):
        if not (common / name).is_file():
            continue
        get = ("--file", str(common / name), "--includes", "--default", "", "--null", "--get")
        # Git outside the database, whose own setup would enter a missing configured checkout.
        # Only the NUL ends the value, which may itself end in a space.
        if configured := git(Path("/"), "config", *get, "core.worktree").removesuffix("\0"):
            found.append((common / configured).resolve())
    return found


def refuse_outside(root: Path, path: Path, *, whole: bool = False) -> None:
    # The root is checked even without a full database, a partial copy can still register one.
    for database in dict.fromkeys([root, *databases(root, whole=whole)]):
        if outside := first_outside(database, path):
            raise SlopmeisterError(f"nested linked worktree {outside}, remove it separately")


def first_outside(common: Path, path: Path) -> Path | None:
    """The first worktree a nested repository registers outside the removed workspace."""
    # A database also serves the one checkout its core.worktree names, which may lie outside.
    for checkout in configured(common):
        if not checkout.is_relative_to(path):
            return checkout
    registrations = common / "worktrees"
    # Reads raise on an unreadable registration, so an unseen outside worktree refuses removal.
    for entry in registrations.iterdir() if registrations.exists() else ():
        registration = entry / "gitdir"
        if not stat.S_ISREG(registration.lstat().st_mode):
            raise SlopmeisterError(
                f"nested Git registration {registration} is not a file, remove it separately"
            )
        pointer = (entry / registration.read_text().strip()).resolve()
        if not pointer.is_relative_to(path):
            return pointer.parent
    return None
