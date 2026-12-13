"""The one link through which delivered text, hooks and services reach this machine's checkout.

The link leads to the main checkout wherever the operator keeps it, so no delivered file names
that folder. An install from a task worktree still links the main checkout, because the worktree
goes away.
"""

import os
from pathlib import Path
import tempfile

from slopmeister.errors import SlopmeisterError
from slopmeister.paths import CHECKOUT, main_checkout

NAME = CHECKOUT
COMMAND = "bin/slopmeister"
# Install would replace the operator's own file or folder here.
REFUSED = "not a link, move it away first"


def usable(checkout: Path) -> bool:
    return os.access(checkout / COMMAND, os.X_OK)


def status(home: Path) -> str:
    link = home / NAME
    # A checkout that itself lives at this path needs no link.
    if usable(link) and os.path.realpath(link) == os.path.realpath(main_checkout()):
        return "unchanged"
    if link.is_symlink():
        return "differs"
    return REFUSED if link.exists() else "missing"


def change(home: Path) -> str:
    link = home / NAME
    now = f", now {link.readlink()}" if link.is_symlink() else ""
    return f"  would link: {NAME} -> {main_checkout()}{now}"


def install(home: Path, backups: Path) -> None:
    """The old target is printed, not backed up, a link holds nothing else."""
    link, target = home / NAME, main_checkout()
    if (target / ".git").is_file() or not usable(target):
        raise SlopmeisterError(
            f"{target} is not a main checkout of Slopmeister with an executable {COMMAND}"
        )
    if link.is_symlink():
        print(f"  {NAME} led to {link.readlink()}")
    link.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=link.parent) as fresh:
        staged = Path(fresh) / link.name
        staged.symlink_to(target)
        staged.replace(link)
