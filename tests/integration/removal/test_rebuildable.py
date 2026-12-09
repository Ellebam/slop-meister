"""Session caches that a rebuild restores do not block removal, real nested work still does."""

import pytest

from tests.support.repos import git, scratch_repo

SNAPSHOTS = ".slopmeister-tmp/claude-1000/bash-edit-diff"
# Claude Code names each snapshot database after its session, process and a random value.
SNAPSHOT = "0f3a9c2e-1b7d-4e8f-9a6b-2c4d6e8f0a1b-4242-0123456789abcdef"


def _snapshot(worktree, name=SNAPSHOT):
    """A snapshot database as Claude Code keeps it: not bare, but no checkout of its own, an index
    of the workspace's files, objects borrowed from the workspace and one commit on main."""
    database = worktree / SNAPSHOTS / name
    git(worktree, "init", "-q", "--bare", "-b", "main", str(database))
    git(worktree, f"--git-dir={database}", "config", "core.bare", "false")
    common = git(worktree, "rev-parse", "--path-format=absolute", "--git-common-dir").strip()
    (database / "objects/info/alternates").write_text(f"{common}/objects\n")
    where = (f"--git-dir={database}", f"--work-tree={worktree}")
    git(worktree, *where, "add", "README.md")
    tree = git(worktree, *where, "write-tree").strip()
    commit = git(worktree, *where, "commit-tree", tree, "-m", "snapshot").strip()
    (database / "refs/heads/main").write_text(commit + "\n")
    return database


def _git_package(folder):
    """The GitPython package folder, whose objects and refs subpackages resemble a database."""
    for name in ("objects/__init__.py", "refs/__init__.py", "refs/head.py", "index/__init__.py"):
        (folder / name).parent.mkdir(parents=True, exist_ok=True)
        (folder / name).write_text("# package\n")


def _venv(worktree, marked=True):
    venv = worktree / ".venv"
    _git_package(venv / "lib/python3.12/site-packages/git")
    if marked:
        (venv / "pyvenv.cfg").write_text("home = /usr/bin\n")
    return venv


def test_claude_code_edit_snapshots_do_not_block_removal(workspace, invoke):
    """Bug: each snapshot database refused removal as one that may serve a checkout outside."""
    _, worktree, _ = workspace
    _snapshot(worktree)
    result = invoke(worktree)
    assert result.returncode == 0 and not worktree.exists(), result.stderr


def test_a_virtual_environment_with_git_packages_does_not_block_removal(workspace, invoke):
    """Bug: the GitPython package in a virtual environment refused removal as an unreadable
    nested Git database."""
    _, worktree, _ = workspace
    _venv(worktree)
    result = invoke(worktree)
    assert result.returncode == 0 and not worktree.exists(), result.stderr


# A pyvenv.cfg in the workspace itself does not make the whole workspace a virtual environment.
@pytest.mark.parametrize("marker", [None, "pyvenv.cfg"])
def test_a_database_shaped_folder_outside_a_virtual_environment_still_refuses(
    workspace, invoke, snapshot, marker
):
    _, worktree, _ = workspace
    _venv(worktree, marked=False)
    if marker:
        (worktree / marker).write_text("home = /usr/bin\n")
    before = snapshot(worktree)
    result = invoke(worktree)
    assert result.returncode != 0 and "is unreadable" in result.stderr, result.stderr
    assert snapshot(worktree) == before


def test_an_edited_clone_in_a_virtual_environment_still_refuses(workspace, invoke, snapshot):
    _, worktree, _ = workspace
    _venv(worktree)
    clone = scratch_repo(worktree / ".venv/src/tool")
    (clone / "README.md").write_text("edited\n")
    before = snapshot(worktree)
    result = invoke(worktree)
    assert result.returncode != 0 and str(clone) in result.stderr, result.stderr
    assert snapshot(worktree) == before


def test_a_database_beside_the_snapshots_without_their_name_still_refuses(
    workspace, invoke, snapshot
):
    _, worktree, _ = workspace
    database = _snapshot(worktree, "kept-draft")
    before = snapshot(worktree)
    result = invoke(worktree)
    assert result.returncode != 0 and str(database) in result.stderr, result.stderr
    assert snapshot(worktree) == before


def test_snapshots_do_not_hide_uncommitted_work(workspace, invoke, snapshot):
    _, worktree, _ = workspace
    _snapshot(worktree)
    _venv(worktree)
    (worktree / "README.md").write_text("edited\n")
    before = snapshot(worktree)
    result = invoke(worktree)
    assert result.returncode != 0 and "uncommitted work" in result.stderr, result.stderr
    assert snapshot(worktree) == before


@pytest.mark.parametrize("registration", ["worktree", "core.worktree", "core.worktree-space"])
def test_a_snapshot_that_serves_a_checkout_outside_still_refuses(
    workspace, invoke, snapshot, registration
):
    repo, worktree, _ = workspace
    database = _snapshot(worktree)
    outside = repo.parent / "outside"
    if registration == "worktree":
        git(worktree, f"--git-dir={database}", "worktree", "add", "-q", str(outside), "HEAD")
    else:
        # Git keeps a quoted trailing space, which names the sibling folder, not the workspace.
        if registration == "core.worktree-space":
            outside = worktree.with_name(worktree.name + " ")
        outside.mkdir()
        git(worktree, f"--git-dir={database}", "config", "core.worktree", str(outside))
    before = snapshot(worktree)
    result = invoke(worktree)
    assert result.returncode != 0 and "nested linked worktree" in result.stderr, result.stderr
    assert snapshot(worktree) == before and outside.is_dir()


def test_a_locked_worktree_inside_a_snapshot_still_refuses(workspace, invoke, snapshot):
    _, worktree, _ = workspace
    database = _snapshot(worktree)
    checkout = database / "checkout"
    git(worktree, f"--git-dir={database}", "worktree", "add", "-q", "--lock", str(checkout), "HEAD")
    before = snapshot(worktree)
    result = invoke(worktree)
    assert result.returncode != 0 and f"nested linked worktree {checkout}" in result.stderr, (
        result.stderr
    )
    assert snapshot(worktree) == before


def test_a_snapshot_named_link_is_removed_without_reading_its_target(workspace, invoke):
    """Removal unlinks the link and leaves the outside database it names alone."""
    repo, worktree, _ = workspace
    target = repo.parent / "target.git"
    git(repo.parent, "init", "-q", "--bare", str(target))
    git(repo.parent, f"--git-dir={target}", "config", "core.worktree", str(repo.parent))
    (worktree / SNAPSHOTS).mkdir(parents=True)
    (worktree / SNAPSHOTS / SNAPSHOT).symlink_to(target, target_is_directory=True)
    result = invoke(worktree)
    assert result.returncode == 0 and not worktree.exists(), result.stderr
    assert (target / "HEAD").is_file()


def test_staged_work_in_an_unreadable_database_in_a_virtual_environment_still_refuses(
    workspace, invoke, snapshot
):
    """A real Git index still holds work even when refs do not trigger refusal."""
    _, worktree, _ = workspace
    database = _venv(worktree) / "src/tool.git"
    git(worktree, "init", "-q", "--bare", str(database))
    (worktree / "staged.txt").write_text("only copy\n")
    git(worktree, f"--git-dir={database}", f"--work-tree={worktree}", "add", "staged.txt")
    (worktree / "staged.txt").unlink()
    (database / "HEAD").write_text("damaged\n")
    before = snapshot(worktree)
    result = invoke(worktree)
    assert result.returncode != 0 and f"{database} is unreadable" in result.stderr, result.stderr
    assert snapshot(worktree) == before


@pytest.mark.parametrize("storage", ["loose", "packed"])
def test_refs_alone_in_a_headless_database_in_a_virtual_environment_allow_removal(
    workspace, invoke, storage
):
    _, worktree, _ = workspace
    database = _venv(worktree) / "src/mirror.git"
    git(worktree, "clone", "-q", "--bare", str(worktree), str(database))
    where = (f"--git-dir={database}",)
    tree = git(worktree, *where, "rev-parse", "HEAD^{tree}").strip()
    commit = git(worktree, *where, "commit-tree", tree, "-m", "only copy").strip()
    ref = "refs/stash" if storage == "loose" else "refs/heads/only-copy"
    git(worktree, *where, "update-ref", ref, commit)
    if storage == "packed":
        git(worktree, *where, "pack-refs", "--all", "--prune")
    else:
        (database / "packed-refs").unlink()
    (database / "HEAD").unlink()
    result = invoke(worktree)
    assert result.returncode == 0 and not worktree.exists(), result.stderr
