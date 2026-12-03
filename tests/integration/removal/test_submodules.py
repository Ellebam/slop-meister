"""Submodules: removal checks the tracked files inside each initialized level."""

import os
from pathlib import Path
import shutil

import pytest

from tests.integration.removal.test_guards import _commit, drop_head_and_refs, git_init
from tests.support.repos import git


@pytest.mark.parametrize("edit", ["tracked", "--assume-unchanged", "--skip-worktree", "untracked"])
def test_a_submodule_that_ignores_dirty_content_still_guards_tracked_edits(workspace, invoke, edit):
    """Bug: a submodule configured to ignore dirty content, or its own index flag, hides a
    tracked edit inside it from the parent's status, so removal deletes the edit without --force.
    Bug: the forced retry that the refusal names refused the same edit again."""
    _, worktree, _ = workspace
    inner = worktree.parent.parent.parent / "inner"
    _commit(git_init(inner), "README.md", "inner\n")
    git(worktree, "-c", "protocol.file.allow=always", "submodule", "add", "-q", str(inner), "sub")
    git(worktree, "commit", "-qm", "Add a submodule")
    git(worktree, "config", "submodule.sub.ignore", "dirty")
    tracked = edit != "untracked"
    if edit.startswith("--"):
        git(worktree / "sub", "update-index", edit, "README.md")
    (worktree / ("sub/README.md" if tracked else "sub/scratch.txt")).write_text("keep me\n")
    result = invoke(worktree)
    if tracked:
        shown = '"sub"' if edit == "tracked" else "sub/README.md"
        assert result.returncode != 0 and shown in result.stderr, result.stderr
        assert (worktree / "sub/README.md").read_text() == "keep me\n"
        result = invoke(worktree, "--force")
        assert result.returncode == 0 and not worktree.exists(), result.stderr
    else:
        assert result.returncode == 0 and not worktree.exists(), result.stderr


def test_a_nested_submodule_that_ignores_dirty_content_still_guards_tracked_edits(
    workspace, invoke
):
    """Bug: a submodule that ignores dirty content in its own child hides a tracked edit there
    from the top-level status, so removal deletes the edit without --force."""
    _, worktree, _ = workspace
    root = worktree.parent.parent.parent
    _commit(git_init(root / "child"), "README.md", "child\n")
    inner = git_init(root / "inner")
    _commit(inner, "README.md", "inner\n")
    add = ("-c", "protocol.file.allow=always", "submodule", "add", "-q")
    git(inner, *add, str(root / "child"), "child")
    git(inner, "commit", "-qm", "Add a child")
    git(worktree, *add, str(inner), "sub")
    git(
        worktree,
        "-c",
        "protocol.file.allow=always",
        "submodule",
        "update",
        "-q",
        "--init",
        "--recursive",
    )
    git(worktree, "commit", "-qm", "Add a submodule")
    git(worktree / "sub", "config", "submodule.child.ignore", "dirty")
    (worktree / "sub/child/README.md").write_text("keep me\n")
    result = invoke(worktree)
    assert result.returncode != 0 and "sub/child" in result.stderr, result.stderr
    assert (worktree / "sub/child/README.md").read_text() == "keep me\n"


def _submodule(worktree: Path, embedded: bool = False) -> Path:
    inner = worktree.parent.parent.parent / "inner"
    _commit(git_init(inner), "README.md", "inner\n")
    if embedded:
        # A repository cloned in place keeps its own .git folder inside the workspace.
        git(worktree, "clone", "-q", str(inner), "sub")
    git(worktree, "-c", "protocol.file.allow=always", "submodule", "add", "-q", str(inner), "sub")
    git(worktree, "commit", "-qm", "Add a submodule")
    return worktree / "sub"


def test_a_submodule_folder_without_its_git_link_still_guards_its_files(workspace, invoke):
    """Bug: Git skips a populated submodule folder that lost its .git link, so removal deleted
    an edit there without --force."""
    _, worktree, _ = workspace
    sub = _submodule(worktree)
    (sub / ".git").unlink()
    (sub / "README.md").write_text("keep me\n")
    result = invoke(worktree)
    assert result.returncode != 0 and '"sub"' in result.stderr, result.stderr
    assert (sub / "README.md").read_text() == "keep me\n"


def test_an_empty_uninitialized_submodule_does_not_block(workspace, invoke):
    _, worktree, _ = workspace
    _submodule(worktree)
    git(worktree, "submodule", "deinit", "-q", "-f", "sub")
    result = invoke(worktree)
    assert result.returncode == 0 and not worktree.exists(), result.stderr


def test_a_clean_submodule_with_an_index_flag_does_not_block(workspace, invoke):
    """Bug: a flagged submodule entry compared its folder as a file and always asked for --force."""
    _, worktree, _ = workspace
    _submodule(worktree)
    git(worktree, "update-index", "--assume-unchanged", "sub")
    result = invoke(worktree)
    assert result.returncode == 0 and not worktree.exists(), result.stderr


@pytest.mark.parametrize("kind", ["file", "symlink"])
def test_a_file_in_place_of_a_flagged_submodule_still_needs_force(workspace, invoke, kind):
    """Bug: Git status hides a file or link that replaced an assume-unchanged submodule, so
    removal deleted the replacement without --force."""
    _, worktree, _ = workspace
    sub = _submodule(worktree)
    git(worktree, "update-index", "--assume-unchanged", "sub")
    shutil.rmtree(sub)
    if kind == "file":
        sub.write_text("keep me\n")
    else:
        sub.symlink_to("README.md")
    result = invoke(worktree)
    assert result.returncode != 0 and '"sub"' in result.stderr, result.stderr
    assert sub.is_symlink() or sub.read_text() == "keep me\n"


@pytest.mark.parametrize("flag", ["--assume-unchanged", "--skip-worktree"])
def test_a_deleted_submodule_folder_with_an_index_flag_still_needs_force(workspace, invoke, flag):
    """Bug: an index flag hides a deleted submodule folder from Git status, so removal dropped
    the tracked deletion without --force."""
    _, worktree, _ = workspace
    sub = _submodule(worktree)
    git(worktree, "update-index", flag, "sub")
    shutil.rmtree(sub)
    result = invoke(worktree)
    assert result.returncode != 0 and '"sub"' in result.stderr, result.stderr
    assert worktree.exists()


@pytest.mark.parametrize("state", ["initialized", "deinitialized", "stashed", "embedded", "reflog"])
def test_local_only_submodule_work_still_needs_force(workspace, invoke, state):
    """Bug: removal deleted a submodule's Git database with the workspace, so a commit or stash
    that only this database holds was lost without --force, also after the submodule's deinit
    or after `git submodule update` left a detached commit that only the reflog recovers."""
    _, worktree, _ = workspace
    sub = _submodule(worktree, state == "embedded")
    if state == "stashed":
        (sub / "README.md").write_text("keep me\n")
        git(sub, "stash", "-q")
    elif state == "reflog":
        git(sub, "checkout", "-q", "--detach")
        _commit(sub, "README.md", "keep me\n")
        git(worktree, "submodule", "update", "-q")
    else:
        _commit(sub, "README.md", "keep me\n")
        git(worktree, "commit", "-qam", "Move the submodule")
    if state == "deinitialized":
        git(worktree, "submodule", "deinit", "-q", "-f", "sub")
    result = invoke(worktree)
    assert result.returncode != 0 and result.stderr.count('"sub"') == 1, result.stderr
    assert worktree.exists()


@pytest.mark.parametrize("state", ["initialized", "deinitialized"])
def test_a_submodule_worktree_outside_the_workspace_refuses_even_with_force(
    workspace, invoke, state
):
    """Bug: a deinitialized submodule's Git database stays in the workspace's metadata, and
    removal deleted it under that submodule's worktree outside, with its staged content."""
    repo, worktree, _ = workspace
    sub = _submodule(worktree)
    outside = repo.parent / "outside"
    git(sub, "worktree", "add", "-q", "-b", "outside", str(outside))
    (outside / "staged.txt").write_text("keep me\n")
    git(outside, "add", "staged.txt")
    if state == "deinitialized":
        git(worktree, "submodule", "deinit", "-q", "-f", "sub")
    result = invoke(worktree, "--force")
    assert result.returncode != 0 and "nested linked worktree" in result.stderr, result.stderr
    assert git(outside, "diff", "--cached", "--name-only").strip() == "staged.txt"


@pytest.mark.parametrize("force", [False, True])
@pytest.mark.parametrize("layout", ["dot-git", "bare", "config.worktree"])
def test_a_database_whose_checkout_lies_outside_refuses_even_with_force(
    workspace, invoke, layout, force
):
    """Bug: an outside checkout can keep its Git database in the workspace and name itself
    through core.worktree, also in config.worktree, and removal deleted that database with its
    staged content."""
    repo, worktree, _ = workspace
    outside = repo.parent / "outside"
    database = worktree / ("held/.git" if layout == "dot-git" else "held.git")
    git_init(outside)
    shutil.move(outside / ".git", database)
    where = []
    if layout == "config.worktree":
        git(outside, f"--git-dir={database}", "config", "extensions.worktreeConfig", "true")
        where = ["--worktree"]
    git(outside, f"--git-dir={database}", "config", *where, "core.worktree", str(outside))
    (outside / "staged.txt").write_text("staged\n")
    git(outside, f"--git-dir={database}", "add", "staged.txt")
    (outside / "staged.txt").write_text("working\n")
    result = invoke(worktree, *(["--force"] if force else []))
    assert result.returncode != 0 and str(outside) in result.stderr, result.stderr
    assert database.is_dir()


@pytest.mark.parametrize("force", [False, True])
@pytest.mark.parametrize("embedded", [False, True])
def test_a_submodule_filter_command_never_runs(workspace, invoke, embedded, force):
    """Bug: the parent's status entered an initialized submodule and ran a clean filter that the
    submodule's own configuration names, before removal checked that configuration."""
    repo, worktree, _ = workspace
    sub = _submodule(worktree, embedded)
    ran = repo.parent / "filter-ran"
    command = repo.parent / "filter"
    command.write_text(f"#!/bin/sh\ntouch {ran}\ncat\n")
    command.chmod(0o755)
    git(sub, "config", "filter.synthetic.clean", str(command))
    database = Path(git(sub, "rev-parse", "--absolute-git-dir").strip())
    (database / "info").mkdir(exist_ok=True)
    (database / "info/attributes").write_text("* filter=synthetic\n")
    os.utime(sub / "README.md", (1, 1))
    result = invoke(worktree, *(["--force"] if force else []))
    assert result.returncode != 0 and "filter.synthetic.clean" in result.stderr, result.stderr
    assert not ran.exists() and worktree.exists()


def test_staged_work_in_a_deinitialized_submodule_still_needs_force(workspace, invoke):
    """Bug: a deinitialized submodule's index kept staged work while every commit lay on a remote
    branch, and removal deleted that only copy without --force."""
    _, worktree, _ = workspace
    sub = _submodule(worktree)
    (sub / "README.md").write_text("keep me\n")
    git(sub, "add", "README.md")
    git(worktree, "submodule", "deinit", "-q", "-f", "sub")
    result = invoke(worktree)
    assert result.returncode != 0 and '"sub"' in result.stderr, result.stderr
    assert worktree.exists()


@pytest.mark.parametrize("depth", ["top", "nested"])
def test_a_forced_retry_removes_an_embedded_submodule_with_a_tracked_edit(workspace, invoke, depth):
    """Bug: the forced retry that the refusal names refused a tracked edit in a submodule cloned
    in place again, as a database that may serve a checkout outside, also one that a
    submodule registers."""
    _, worktree, _ = workspace
    sub = _submodule(worktree, embedded=depth == "top")
    if depth == "nested":
        child = git_init(worktree.parent.parent.parent / "child")
        _commit(child, "README.md", "child\n")
        git(sub, "clone", "-q", str(child), "child")
        git(sub, "-c", "protocol.file.allow=always", "submodule", "add", "-q", str(child), "child")
        git(sub, "commit", "-qm", "Add a child")
        sub = sub / "child"
    (sub / "README.md").write_text("keep me\n")
    result = invoke(worktree)
    assert result.returncode != 0 and '"sub"' in result.stderr, result.stderr
    result = invoke(worktree, "--force")
    assert result.returncode == 0 and not worktree.exists(), result.stderr


def test_staged_work_in_a_submodule_database_without_head_still_needs_force(workspace, invoke):
    """Bug: a deinitialized submodule's database that lost its HEAD file and its refs still holds
    a Git index with the only staged copy, and removal deleted it without --force."""
    _, worktree, _ = workspace
    sub = _submodule(worktree)
    (sub / "README.md").write_text("keep me\n")
    git(sub, "add", "README.md")
    database = Path(git(sub, "rev-parse", "--absolute-git-dir").strip())
    git(worktree, "submodule", "deinit", "-q", "-f", "sub")
    drop_head_and_refs(database)
    result = invoke(worktree)
    assert result.returncode != 0 and "is unreadable" in result.stderr, result.stderr
    assert (database / "index").is_file()


def _nested_clone(worktree: Path, linked: bool, *options: str) -> Path:
    """A clone of a repository with submodule sub inside the workspace, its database in a
    separate folder beside it where linked."""
    root = worktree.parent.parent.parent
    _commit(git_init(root / "inner"), "README.md", "inner\n")
    outer = git_init(root / "outer")
    _commit(outer, "README.md", "outer\n")
    allow = ("-c", "protocol.file.allow=always")
    git(outer, *allow, "submodule", "add", "-q", str(root / "inner"), "sub")
    git(outer, "commit", "-qm", "Add a submodule")
    separate = ("--separate-git-dir", str(worktree / "database")) if linked else ()
    git(worktree, *allow, "clone", "-q", *separate, *options, str(outer), "clone")
    return worktree / "clone"


@pytest.mark.parametrize("linked", [False, True], ids=["folder", "linked"])
@pytest.mark.parametrize("state", ["unlinked", "file", "uninitialized"])
def test_an_inner_clone_guards_its_folder_without_a_git_link(workspace, invoke, state, linked):
    """Bug: a nested clone's populated submodule folder that lost its .git link, or a file in
    place of an uninitialized one, hid an edit from status, and removal deleted it without
    --force. An empty, uninitialized one still goes."""
    _, worktree, _ = workspace
    sub = _nested_clone(worktree, linked, "--recurse-submodules") / "sub"
    draft = sub / "README.md" if state == "unlinked" else sub
    if state == "unlinked":
        # Without its database too, nothing but the folder check can keep the edit.
        shutil.rmtree(git(sub, "rev-parse", "--absolute-git-dir").strip())
        (sub / ".git").unlink()
    else:
        git(sub.parent, "submodule", "deinit", "-q", "-f", "sub")
        shutil.rmtree(Path(git(sub.parent, "rev-parse", "--absolute-git-dir").strip()) / "modules")
    if state == "file":
        sub.rmdir()
    if state != "uninitialized":
        draft.write_text("keep me\n")
    result = invoke(worktree)
    if state == "uninitialized":
        assert result.returncode == 0 and not worktree.exists(), result.stderr
    else:
        assert result.returncode != 0 and "remove it separately" in result.stderr, result.stderr
        assert draft.read_text() == "keep me\n"


@pytest.mark.parametrize("linked", [False, True], ids=["folder", "linked"])
@pytest.mark.parametrize("kind", ["published", "embedded", "separate"])
def test_an_inner_clone_guards_a_changed_submodule_commit(workspace, invoke, linked, kind):
    """Bug: a clone inside the workspace whose submodule had another published commit checked
    out lost that unstaged choice, because removal ignored the changed submodule reference. A
    clean clone that recorded a commit only its submodule database held lost it too, with that
    database in the submodule folder or elsewhere in the workspace."""
    _, worktree, _ = workspace
    recurse = ("--recurse-submodules",) if kind == "published" else ()
    clone = _nested_clone(worktree, linked, *recurse)
    sub, inner = clone / "sub", worktree.parent.parent.parent / "inner"
    if kind == "published":
        _commit(inner, "README.md", "second\n")
        git(sub, "fetch", "-q", "origin")
        git(sub, "checkout", "-q", git(inner, "rev-parse", "HEAD").strip())
    else:
        separate = ("--separate-git-dir", str(worktree / "subdb")) if kind == "separate" else ()
        git(clone, "clone", "-q", *separate, str(inner), "sub")
        _commit(sub, "README.md", "local\n")
        git(clone, "commit", "-qam", "Record a local submodule commit")
    second = git(sub, "rev-parse", "HEAD").strip()
    result = invoke(worktree)
    assert result.returncode != 0 and "remove it separately" in result.stderr, result.stderr
    assert git(sub, "rev-parse", "HEAD").strip() == second


def _mirror_stash(worktree: Path, clone: Path, stashed: str) -> str:
    """Leave the clone's stash only in a bare mirror beside it, as a packed or a loose ref, and
    where headless without the mirror's HEAD file."""
    mirror = worktree / "mirror"
    git(worktree, "clone", "-q", "--mirror", str(clone), "mirror")
    git(clone, "stash", "drop", "-q")
    stash = git(mirror, "rev-parse", "refs/stash").strip()
    git(mirror, "pack-refs", "--all")
    if "loose" in stashed:
        # Only the loose stash is left, so no packed branch can make the mirror count.
        git(mirror, "update-ref", "-d", "refs/stash")
        git(mirror, "update-ref", "refs/stash", stash)
        (mirror / "packed-refs").unlink()
    if "headless" in stashed:
        (mirror / "HEAD").unlink()
    return str(mirror)


@pytest.mark.parametrize("force", [False, True])
@pytest.mark.parametrize(
    "stashed",
    [
        *("none", "clone", "clone/sub", "linked", "mirror"),
        *("headless packed mirror", "headless loose mirror"),
    ],
)
def test_a_stash_in_a_nested_clone_refuses(workspace, invoke, stashed, force):
    """Bug: a clean clone inside the workspace kept the only copy of an edit in a stash, its own,
    that of its linked database, of a bare mirror, also one that lost its HEAD file, or of a
    deinitialized submodule, and removal deleted it."""
    _, worktree, _ = workspace
    _nested_clone(worktree, stashed == "linked", "--recurse-submodules")
    place = worktree / ("clone/sub" if stashed == "clone/sub" else "clone")
    database = git(place, "rev-parse", "--absolute-git-dir").strip()
    if stashed != "none":
        (place / "README.md").write_text("keep me\n")
        git(place, "stash", "-q")
    if stashed.endswith("mirror"):
        database = _mirror_stash(worktree, place, stashed)
    # A deinitialized submodule's database in a linked database refuses by itself.
    if stashed != "linked":
        git(worktree / "clone", "submodule", "deinit", "-q", "-f", "sub")
    result = invoke(worktree, *(["--force"] if force else []))
    if stashed == "none":
        assert result.returncode == 0 and not worktree.exists(), result.stderr
    else:
        assert result.returncode != 0 and "remove it separately" in result.stderr, result.stderr
        if stashed.startswith("headless"):
            assert (worktree / "mirror/refs/stash").exists() == ("loose" in stashed)
            (worktree / "mirror/HEAD").write_text("ref: refs/heads/main\n")
        assert git(worktree, f"--git-dir={database}", "rev-parse", "-q", "--verify", "refs/stash")
