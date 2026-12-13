"""Reverse a slot allocation whose launch failed before a worker could open."""

from __future__ import annotations

import os
from pathlib import Path
import shutil
import sys
import tempfile

from slopmeister.removal import remove_tree
from slopmeister.slots import allocation


def _delivered(claim: allocation.Claim) -> bool:
    """The worktree carries this run's allocation, so this run created it and its branch."""
    try:
        delivered = (claim.live.worktree / allocation.ALLOCATION).read_bytes()
        return delivered == (claim.data / allocation.ALLOCATION).read_bytes()
    except OSError:
        return False


def discard(claim: allocation.Claim) -> None:
    if claim.lease is not None:
        os.close(claim.lease)
    log = claim.data / "setup.log"
    if log.exists():
        if log.is_symlink() or not log.is_file():
            raise ValueError("setup log ownership is uncertain; allocation retained")
        saved = Path(tempfile.mkdtemp(prefix=f"{claim.live.name}.failed-", dir=claim.data.parent))
        log.rename(saved / log.name)
        print(f"slot: setup diagnostics retained at {saved / log.name}", file=sys.stderr)
    shutil.rmtree(claim.data, ignore_errors=True)


def run(claim: allocation.Claim, start: str) -> None:
    project = f"{claim.live.target}-slot{claim.live.slot}"
    print(f"slot: up failed, releasing {project}", file=sys.stderr)
    if claim.compose:
        allocation.remove_project(project)
    worktree = claim.live.worktree
    root = worktree.parent.parent
    own = bool(start) and _delivered(claim)
    if worktree.is_dir():
        allocation.run(
            ["git", "-C", str(root), "worktree", "remove", "--force", str(worktree)],
            ok=False,
            timeout=allocation.REMOVE_TIMEOUT,
        )
        if worktree.exists():
            remove_tree(worktree)
        allocation.run(["git", "-C", str(root), "worktree", "prune"])
    if own:
        # Git deletes the branch only while it still points at the commit it was created from.
        ref = f"refs/heads/{claim.live.name}"
        allocation.run(
            ["git", "-C", str(root), "update-ref", "-d", ref, start], capture=True, ok=False
        )
    discard(claim)
