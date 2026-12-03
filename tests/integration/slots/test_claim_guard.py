"""slot:down keeps a worktree whose issue claim is still active."""

import shutil

import pytest

from slopmeister.claims import evidence
from slopmeister.errors import SlopmeisterError
from slopmeister.slots import claimed
from tests.support import repos


@pytest.mark.parametrize("lost", ["link", "directory"])
def test_down_refuses_an_active_claim_whose_worktree_lost_its_git_link(tmp_path, lost):
    """Bug: teardown pruned the Git metadata, and with it an active claim's receipt."""
    root = repos.scratch_repo(tmp_path / "repo").resolve()
    repos.git(root, "worktree", "add", "-q", "-b", "scratch-one", ".worktrees/scratch-one")
    worktree = root / ".worktrees/scratch-one"
    receipt = root / ".git/worktrees/scratch-one" / evidence.RECEIPT
    receipt.parent.mkdir()
    evidence.save(receipt, {"issue": 7, "phase": "claimed"})
    if lost == "link":
        (worktree / ".git").unlink()
    else:
        shutil.rmtree(worktree)
    with pytest.raises(SlopmeisterError, match=r"issue 7 .*--abandon --handoff"):
        claimed.refuse(worktree, "scratch")
