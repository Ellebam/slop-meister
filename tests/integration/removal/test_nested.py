"""Removal does not strand another worktree's records or claim behind a removed parent."""

import json
import os
from pathlib import Path

import pytest

from tests.support.repos import git, scratch_repo


@pytest.mark.parametrize("owner", ["same", "same-linkless", "foreign", "foreign-relative"])
def test_nested_registered_worktree_refuses_container_deletion(workspace, invoke, snapshot, owner):
    """Bug: force deleted a nested claimed worktree and left its registry and claim as ghosts."""
    repo, worktree, _ = workspace
    source = repo if owner.startswith("same") else scratch_repo(repo.parent / "foreign")
    nested = worktree / "inner"
    git(source, "worktree", "add", "-q", "-b", "inner", str(nested))
    receipt = source / ".git/worktrees/inner/slopmeister-config/issue.json"
    receipt.parent.mkdir()
    receipt.write_text(json.dumps({"phase": "claimed", "issue": 9}))
    (nested / "work.txt").write_text("unshipped child work")
    if owner == "foreign-relative":
        metadata = receipt.parent.parent
        pointer = metadata / "gitdir"
        pointer.write_text(os.path.relpath(nested / ".git", metadata) + "\n")
        (nested / ".git").write_text("gitdir: " + os.path.relpath(metadata, nested) + "\n")
    if owner == "same-linkless":
        (nested / ".git").unlink()
    before = snapshot(worktree)
    result = invoke(worktree, "--force")
    assert result.returncode != 0 and snapshot(worktree) == before
    assert receipt.exists()
    if owner != "foreign-relative":
        assert str(nested) in git(source, "worktree", "list")


def test_foreign_git_worktree_is_not_a_forgotten_local_workspace(workspace, invoke, snapshot):
    """Bug: a foreign locked dirty worktree was deleted while its owner still registered it."""
    repo, worktree, _ = workspace
    foreign = scratch_repo(repo.parent / "foreign")
    target = worktree.parent / "foreign"
    git(foreign, "worktree", "add", "-q", "-b", "foreign", str(target))
    git(foreign, "worktree", "lock", str(target))
    (target / "work.txt").write_text("unshipped foreign work")
    before = snapshot(target)
    result = invoke(target, "--force")
    assert result.returncode != 0 and snapshot(target) == before
    assert "locked" in git(foreign, "worktree", "list", "--porcelain")


def _fixture_repository(scratch, outside, layout):
    """A fixture repository in scratch whose checkout or worktree may lie outside it."""
    if layout == "dotgit":
        (scratch / "project").mkdir(parents=True)
        git(
            scratch, "init", "-q", "--separate-git-dir", str(scratch / "project/.git"), str(outside)
        )
        git(outside, "commit", "-q", "--allow-empty", "-m", "init")
        git(outside, "worktree", "add", "-q", "-b", "inner", str(scratch / "inner"))
        return
    project = scratch_repo(scratch / "project")
    if layout == "inside":
        git(project, "worktree", "add", "-q", "-b", "inner", str(project / ".worktrees/inner"))
    else:
        git(project, "worktree", "add", "-q", "-b", "outside", str(outside))


@pytest.mark.parametrize("layout", ["inside", "external", "unreadable", "dotgit"])
def test_fixture_repository_in_scratch_never_strands_a_worktree(
    workspace, invoke, snapshot, layout
):
    """Bug: removal deleted Git metadata that a checkout outside the workspace still used."""
    repo, worktree, _ = workspace
    with (repo / ".git/info/exclude").open("a") as stream:
        stream.write("/.slopmeister-tmp/\n")
    scratch = worktree / ".slopmeister-tmp/pytest-of-user"
    outside = repo.parent / "outside"
    _fixture_repository(scratch, outside, layout)
    registration = scratch / "project/.git/worktrees/outside"
    before = snapshot(worktree)
    mode = registration.stat().st_mode if layout == "unreadable" else 0
    if layout == "unreadable":
        registration.chmod(0)
    try:
        result = invoke(worktree, "--force")
    finally:
        if layout == "unreadable":
            registration.chmod(mode)
    assert result.returncode != 0, result.stderr
    assert "nested linked worktree" in result.stderr or "Permission denied" in result.stderr
    assert snapshot(worktree) == before
    if layout != "inside":
        assert git(outside, "rev-parse", "HEAD")


def test_separate_git_dir_repository_with_an_outside_worktree_refuses(workspace, invoke):
    """Bug: a nested repository's metadata inside the tree is deleted under an outside worktree."""
    repo, worktree, _ = workspace
    nested = worktree / "inner"
    nested.mkdir()
    metadata = worktree / "inner-metadata"
    git(nested, "init", "-q", "--separate-git-dir", str(metadata))
    git(nested, "commit", "-q", "--allow-empty", "-m", "Initial")
    outside = repo.parent / "outside"
    git(nested, "worktree", "add", "-q", "-b", "outside", str(outside))
    result = invoke(worktree, "--force")
    assert result.returncode != 0 and "nested linked worktree" in result.stderr
    assert outside.is_dir() and metadata.is_dir()


def _draft(target: Path, database: Path, beside: str) -> None:
    """A checkout at target whose database lies in the workspace, with a draft in its index."""
    git(target, "init", "-q", "--separate-git-dir", str(database))
    (target / "draft.txt").write_text("keep me\n")
    link = (target / "draft.txt", database.parent / "draft.txt")
    if beside == "link-first":
        os.link(*link)
    git(target, "add", "draft.txt")
    if beside in ("link-committed", "link-first"):
        git(target, "commit", "-qm", "Only here")
    if beside in ("link", "link-committed"):
        os.link(*link)
        (target / "draft.new").write_text("working\n")
        (target / "draft.new").replace(target / "draft.txt")
    elif beside != "link-first":
        (target / "draft.txt").write_text("working\n")


@pytest.mark.parametrize("force", [False, True])
# A name after the plus is a file written beside the database.
@pytest.mark.parametrize(
    "layout",
    [
        "held",
        "cache/.git",
        "cache/.git+README.md",
        "cache/.git+draft.txt",
        "cache/.git+copy",
        "cache/.git+link",
        "cache/.git+link-committed",
        "cache/.git+link-first",
    ],
)
@pytest.mark.parametrize("checkout", ["outside", "inside"])
def test_a_separate_git_dir_whose_checkout_lies_outside_refuses(
    workspace, invoke, checkout, layout, force
):
    """Bug: a database made with --separate-git-dir records no checkout, so removal deleted it
    under a checkout outside the workspace, with that checkout's only staged draft, also when
    the database folder is named .git, with or without a file beside it, a copy of the draft or a
    hard link that kept the recorded draft, also a committed one, after an atomic save outside, or
    that shares the committed draft with the checkout outside. Bug: a checkout inside claimed its
    database by its .git link, and removal deleted the only copy of its staged draft, or of the
    working edit of its committed draft."""
    repo, worktree, _ = workspace
    database, _, beside = layout.partition("+")
    target = repo.parent / "outside" if checkout == "outside" else worktree / "inner"
    target.mkdir()
    (worktree / database).parent.mkdir(exist_ok=True)
    if beside and not beside.startswith("link"):
        # A copy of the staged draft matches the index content, but is not the file it recorded.
        name, text = ("draft.txt", "keep me\n") if beside == "copy" else (beside, "beside\n")
        (worktree / database).parent.joinpath(name).write_text(text)
    _draft(target, worktree / database, beside)
    result = invoke(worktree, *(["--force"] if force else []))
    if checkout == "inside" and beside == "link-first":
        assert result.returncode == 0 and not worktree.exists(), result.stderr
        return
    refusal = "has uncommitted changes" if checkout == "inside" else "nested Git database"
    assert result.returncode != 0 and refusal in result.stderr, result.stderr
    assert git(target, "show", ":draft.txt") == "keep me\n"
    assert (target / "draft.txt").read_text() == (
        "keep me\n" if beside == "link-first" else "working\n"
    )


@pytest.mark.parametrize("kind", ["clone", "empty"])
def test_an_own_nested_repository_does_not_block(workspace, invoke, kind):
    """A clone in place holds the very files its index recorded, and an empty one loses nothing.
    Bug: inspection ran the command that the nested repository names as its monitor."""
    repo, worktree, _ = workspace
    if kind == "clone":
        git(worktree, "clone", "-q", str(repo), "cache")
    else:
        git(worktree, "init", "-q", "cache")
    ran = repo.parent / "monitor-ran"
    monitor = repo.parent / "monitor"
    monitor.write_text(f"#!/bin/sh\ntouch {ran}\n")
    monitor.chmod(0o755)
    git(worktree / "cache", "config", "core.fsmonitor", str(monitor))
    result = invoke(worktree)
    assert result.returncode == 0 and not worktree.exists(), result.stderr
    assert not ran.exists()


@pytest.mark.parametrize("edited", [False, True])
@pytest.mark.parametrize("layout", ["clone", "separate", "outside"])
def test_a_hidden_edit_in_an_own_nested_clone_refuses(workspace, invoke, layout, edited):
    """Bug: an edit flagged assume-unchanged was missing from status, the other tracked file
    proved the checkout, or its .git link named a database inside or outside the workspace, and
    removal deleted the only copy of the edit."""
    repo, worktree, _ = workspace
    checkout = worktree / "cache"
    if layout == "clone":
        git(worktree, "clone", "-q", str(repo), "cache")
    else:
        checkout.mkdir()
        held = worktree / "held" if layout == "separate" else repo.parent / "held"
        git(checkout, "init", "-q", "--separate-git-dir", str(held))
    for name in ("kept.txt", "draft.txt"):
        (checkout / name).write_text("committed\n")
    git(checkout, "add", "kept.txt", "draft.txt")
    git(checkout, "commit", "-q", "-m", "Two files")
    git(checkout, "update-index", "--assume-unchanged", "draft.txt")
    if edited:
        (checkout / "draft.txt").write_text("only here\n")
    result = invoke(worktree)
    if edited:
        refusal = "nested Git database" if layout == "clone" else "has uncommitted changes"
        assert result.returncode != 0 and refusal in result.stderr, result.stderr
        assert (checkout / "draft.txt").read_text() == "only here\n"
    else:
        assert result.returncode == 0 and not worktree.exists(), result.stderr


@pytest.mark.parametrize("damage", ["moved", "truncated"])
@pytest.mark.parametrize("force", [False, True])
def test_a_nested_link_to_a_moved_database_refuses(workspace, invoke, force, damage):
    """Bug: a checkout whose .git link named a database Git could no longer read, or named none,
    skipped the edit check, and removal deleted the only copy of its edit."""
    repo, worktree, _ = workspace
    checkout, held = worktree / "cache", repo.parent / "held"
    checkout.mkdir()
    git(checkout, "init", "-q", "--separate-git-dir", str(held))
    (checkout / "draft.txt").write_text("committed\n")
    git(checkout, "add", "draft.txt")
    git(checkout, "commit", "-q", "-m", "Draft")
    (checkout / "draft.txt").write_text("only here\n")
    if damage == "moved":
        held.rename(repo.parent / "moved")
    else:
        (checkout / ".git").write_text("gitd")
    result = invoke(worktree, *(["--force"] if force else []))
    assert result.returncode != 0 and "no readable Git database" in result.stderr, result.stderr
    assert (checkout / "draft.txt").read_text() == "only here\n"


@pytest.mark.parametrize("damage", ["truncated", "missing"])
@pytest.mark.parametrize("layout", ["clone", "separate"])
@pytest.mark.parametrize("force", [False, True])
def test_a_nested_database_with_a_damaged_head_keeps_its_staged_draft(
    workspace, invoke, force, layout, damage
):
    """Bug: a nested database whose HEAD Git could no longer read counted as an empty
    placeholder, or as no database under another name than .git, and removal deleted the draft
    that only its index held."""
    repo, worktree, _ = workspace
    if layout == "clone":
        git(worktree, "clone", "-q", str(repo), "cache")
        checkout, database = worktree / "cache", worktree / "cache/.git"
    else:
        checkout, database = repo.parent / "outside", worktree / "db"
        git(repo.parent, "clone", "-q", "--separate-git-dir", str(database), str(repo), "outside")
    (checkout / "draft.txt").write_text("only here\n")
    git(checkout, "add", "draft.txt")
    if damage == "missing":
        (database / "HEAD").unlink()
    else:
        (database / "HEAD").write_text("ref")
    result = invoke(worktree, *(["--force"] if force else []))
    assert result.returncode != 0 and "readable" in result.stderr, result.stderr
    assert (database / "index").is_file()


@pytest.mark.parametrize("place", ["workspace", "nested"])
def test_a_repository_filter_command_never_runs(workspace, invoke, place):
    """Bug: status and the comparison of a flagged file ran a clean filter command that the
    repository's own configuration names."""
    repo, worktree, _ = workspace
    checkout = worktree / "cache" if place == "nested" else worktree
    if place == "nested":
        git(worktree, "clone", "-q", str(repo), "cache")
    ran = repo.parent / "filter-ran"
    command = repo.parent / "filter"
    command.write_text(f"#!/bin/sh\ntouch {ran}\ncat\n")
    command.chmod(0o755)
    tracked = git(checkout, "ls-files").split()[0]
    if place == "workspace":
        # Status skips a flagged file, so removal compares it with its own Git call.
        git(checkout, "update-index", "--assume-unchanged", tracked)
    git(checkout, "config", "filter.synthetic.clean", str(command))
    common = Path(git(checkout, "rev-parse", "--path-format=absolute", "--git-common-dir").strip())
    (common / "info").mkdir(exist_ok=True)
    (common / "info/attributes").write_text("* filter=synthetic\n")
    os.utime(checkout / tracked, (1, 1))
    result = invoke(worktree)
    assert result.returncode != 0 and "filter.synthetic.clean" in result.stderr, result.stderr
    assert not ran.exists() and worktree.exists()


def test_a_database_without_an_index_but_with_history_refuses(workspace, invoke):
    """Bug: without an index nothing shows whose checkout a database serves, and removal deleted
    the history of a checkout outside."""
    repo, worktree, _ = workspace
    outside, database = repo.parent / "outside", worktree / "cache/.git"
    outside.mkdir()
    database.parent.mkdir()
    git(outside, "init", "-q", "--separate-git-dir", str(database))
    git(outside, "commit", "-q", "--allow-empty", "-m", "Only here")
    (database / "index").unlink(missing_ok=True)
    result = invoke(worktree)
    assert result.returncode != 0 and "nested Git database" in result.stderr, result.stderr
    assert git(outside, "log", "--format=%s") == "Only here\n"


def test_a_copy_of_committed_files_does_not_claim_a_database(workspace, invoke):
    """Bug: a copy of the committed files beside a database looked like its checkout, and removal
    deleted the history of the checkout outside that the database serves."""
    repo, worktree, _ = workspace
    outside, database = repo.parent / "outside", worktree / "cache/.git"
    outside.mkdir()
    database.parent.mkdir()
    git(outside, "init", "-q", "--separate-git-dir", str(database))
    (outside / "draft.txt").write_text("keep me\n")
    git(outside, "add", "draft.txt")
    git(outside, "commit", "-q", "-m", "Only here")
    (database.parent / "draft.txt").write_text("keep me\n")
    result = invoke(worktree)
    assert result.returncode != 0 and "nested Git database" in result.stderr, result.stderr
    assert git(outside, "log", "--format=%s") == "Only here\n"


def test_a_folder_that_only_looks_like_a_git_database_does_not_block(workspace, invoke):
    """Bug: an untracked fixture with an empty HEAD file, an objects folder and an index file
    that is no Git index, or with only an empty .git folder or one holding a placeholder file,
    which Git reads as no repository, blocked removal as a nested database."""
    _, worktree, _ = workspace
    (worktree / "fixture/objects").mkdir(parents=True)
    (worktree / "fixture/HEAD").touch()
    (worktree / "fixture/index").write_text("home page\n")
    (worktree / "empty/.git").mkdir(parents=True)
    (worktree / "placeholder/.git").mkdir(parents=True)
    (worktree / "placeholder/.git/.gitkeep").touch()
    result = invoke(worktree)
    assert result.returncode == 0 and not worktree.exists(), result.stderr


@pytest.mark.parametrize("head", ["kept", "lost"])
@pytest.mark.parametrize("force", [False, True])
@pytest.mark.parametrize("place", ["inside", "session"])
def test_a_bare_repository_with_an_outside_worktree_refuses(workspace, invoke, place, force, head):
    """Bug: a bare repository has no .git folder, so removal deleted its database under a linked
    worktree outside the workspace, with that worktree's staged content, also when the removed
    session itself was the bare repository or the bare repository lost its HEAD file."""
    repo, worktree, env = workspace
    session = worktree if place == "inside" else Path(env["PLOT_SESSION_ROOT"]) / "store"
    bare = worktree / "store" if place == "inside" else session
    git(repo.parent, "clone", "-q", "--bare", str(repo), str(bare))
    outside = repo.parent / "outside"
    git(bare, "worktree", "add", "-q", "-b", "outside", str(outside))
    (outside / "staged.txt").write_text("keep me\n")
    git(outside, "add", "staged.txt")
    saved = (bare / "HEAD").read_text()
    if head == "lost":
        (bare / "HEAD").unlink()
    result = invoke(session, *(["--force"] if force else []))
    assert result.returncode != 0 and "nested linked worktree" in result.stderr, result.stderr
    (bare / "HEAD").write_text(saved)
    assert git(outside, "diff", "--cached", "--name-only").strip() == "staged.txt"


@pytest.mark.parametrize("kind", ["symlink", "pipe"])
@pytest.mark.parametrize("layout", ["link", "registration"])
def test_nested_git_metadata_that_is_no_file_refuses(workspace, invoke, tmp_path, kind, layout):
    """Bug: a symlinked link hides a nested worktree, and a pipe hangs the read."""
    _, worktree, _ = workspace
    nested = worktree / "inner"
    nested.mkdir()
    pointer = nested / ".git"
    if layout == "registration":
        pointer = pointer / "worktrees/inner/gitdir"
        pointer.parent.mkdir(parents=True)
    if kind == "symlink":
        target = tmp_path / "gitfile"
        target.write_text("gitdir: /nowhere\n")
        pointer.symlink_to(target)
    else:
        os.mkfifo(pointer)
    result = invoke(worktree, "--force")
    assert result.returncode != 0 and "is not a file" in result.stderr
    assert worktree.is_dir()
