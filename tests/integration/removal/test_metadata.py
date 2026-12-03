"""Git databases inside Git metadata that removal deletes, which may serve a checkout outside."""

from pathlib import Path

import pytest

from tests.integration.removal.test_guards import _commit, git_init
from tests.support.repos import git


def _outside_with_staged_work(root: Path, database: Path) -> Path:
    """A clone outside whose separate database is database, holding a staged-only version."""
    source, outside = root / "source", root / "outside"
    _commit(git_init(source), "README.md", "source\n")
    database.parent.mkdir(parents=True, exist_ok=True)
    git(source, "clone", "-q", "--separate-git-dir", str(database), str(source), str(outside))
    (outside / "README.md").write_text("staged only\n")
    git(outside, "add", "README.md")
    return outside


@pytest.mark.parametrize("force", [False, True])
@pytest.mark.parametrize("bare", [False, True])
def test_a_database_inside_a_nested_clones_git_folder_keeps_its_checkout_outside(
    workspace, invoke, force, bare
):
    """Bug: the walk skipped a clean nested clone's .git folder, so removal deleted the index of
    a clone outside whose separate database, or a linked worktree outside whose bare database,
    sat inside it."""
    _, worktree, _ = workspace
    root = worktree.parent.parent.parent
    _commit(git_init(root / "inner"), "README.md", "inner\n")
    git(root / "inner", "clone", "-q", str(root / "inner"), str(worktree / "inner"))
    if bare:
        mirror, outside = worktree / "inner/.git/mirror.git", root / "outside"
        git(root / "inner", "clone", "-q", "--bare", str(root / "inner"), str(mirror))
        git(mirror, "worktree", "add", "-q", "--detach", str(outside))
        (outside / "README.md").write_text("staged only\n")
        git(outside, "add", "README.md")
    else:
        outside = _outside_with_staged_work(root, worktree / "inner/.git/cache")
    result = invoke(worktree, *(["--force"] if force else []))
    shown = "nested linked worktree" if bare else "may serve a checkout outside"
    assert result.returncode != 0 and shown in result.stderr, result.stderr
    assert git(outside, "diff", "--cached", "--name-only").strip() == "README.md"


@pytest.mark.parametrize("force", [False, True])
def test_a_database_below_an_ordinary_objects_folder_in_the_metadata_keeps_its_checkout(
    workspace, invoke, force
):
    """Bug: the metadata scan skipped every folder named objects, so removal deleted the index of
    a clone outside whose separate database sat below an ordinary one."""
    _, worktree, _ = workspace
    metadata = Path(git(worktree, "rev-parse", "--absolute-git-dir").strip())
    database = metadata / "cache/objects/clone.git"
    outside = _outside_with_staged_work(worktree.parent.parent.parent, database)
    result = invoke(worktree, *(["--force"] if force else []))
    assert result.returncode != 0 and "clone.git" in result.stderr, result.stderr
    assert git(outside, "diff", "--cached", "--name-only").strip() == "README.md"


@pytest.mark.parametrize("force", [False, True])
@pytest.mark.parametrize("held", ["nested clone", "metadata"])
def test_a_stash_only_a_mirror_inside_a_nested_clones_git_folder_holds_refuses(
    workspace, invoke, force, held
):
    """Bug: only the nested clone's own database and its submodules' were checked, so removal
    deleted a backup mirror in its .git folder, or in the workspace's own Git metadata, that held
    the only copy of a stash."""
    _, worktree, _ = workspace
    source = git_init(worktree.parent.parent.parent / "inner")
    _commit(source, "README.md", "inner\n")
    git(source, "clone", "-q", str(source), str(worktree / "inner"))
    (source / "README.md").write_text("stashed only\n")
    git(source, "stash", "-q")
    metadata = Path(git(worktree, "rev-parse", "--absolute-git-dir").strip())
    mirror = (worktree / "inner/.git" if held == "nested clone" else metadata) / "backup.git"
    git(source, "clone", "-q", "--mirror", str(source), str(mirror))
    git(source, "stash", "drop", "-q")
    result = invoke(worktree, *(["--force"] if force else []))
    # Unforced removal may refuse the metadata mirror earlier, as untracked metadata.
    named = force or held == "nested clone"
    assert result.returncode != 0 and (not named or "refs/stash" in result.stderr), result.stderr
    assert git(mirror, "rev-parse", "--verify", "-q", "refs/stash").strip()


@pytest.mark.parametrize("force", [False, True])
@pytest.mark.parametrize("held", ["metadata", "workspace", "outside"])
def test_a_stash_in_a_linked_clones_database_refuses_where_removal_deletes_it(
    workspace, invoke, force, held
):
    """Bug: a clean clone's .git link named a database in the workspace's Git metadata or in the
    workspace, and forced removal deleted the only copy of a stash there."""
    repo, worktree, _ = workspace
    folders = {"metadata": repo / ".git/worktrees/scratch", "workspace": worktree}
    database = folders.get(held, repo.parent) / "held.git"
    source = git_init(repo.parent / "source")
    _commit(source, "README.md", "source\n")
    inner = worktree / "inner"
    git(source, "clone", "-q", "--separate-git-dir", str(database), str(source), str(inner))
    (inner / "README.md").write_text("stashed only\n")
    git(inner, "stash", "-q")
    result = invoke(worktree, *(["--force"] if force else []))
    if held == "outside":
        assert result.returncode == 0 and not worktree.exists(), result.stderr
    else:
        # Unforced removal may refuse earlier, on the database as untracked metadata.
        assert result.returncode != 0 and (not force or "refs/stash" in result.stderr)
    assert git(repo.parent, f"--git-dir={database}", "rev-parse", "-q", "--verify", "refs/stash")
