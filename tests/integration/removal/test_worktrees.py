"""The public command removes locked delivery and recovers failed Git removal."""

import json
from pathlib import Path
import shlex
import shutil
import stat
import subprocess

import pytest

from tests.integration.removal.test_guards import (
    _commit,
    _separate_submodule,
    drop_head_and_refs,
    git_init,
)
from tests.support.removal_orca import ORCA
from tests.support.repos import git


def _deinitialized(worktree):
    """A submodule database left in the workspace's Git metadata after its submodule's deinit."""
    database = Path(git(worktree, "rev-parse", "--absolute-git-dir").strip()) / "subdb"
    _separate_submodule(worktree, database)
    git(worktree, "commit", "-qm", "Add a submodule")
    return database


def _deinit(sub):
    """What a submodule's deinit leaves, done by hand because Git's deinit cannot update the
    configuration of a database outside the modules folder: an empty folder and no registration."""
    shutil.rmtree(sub)
    sub.mkdir()
    git(sub.parent, "config", "--remove-section", "submodule.sub")


def test_removal_makes_orca_forget_the_worktree_and_keeps_the_branch(workspace, invoke, tmp_path):
    """Bug: Orca kept a removed worktree that a tab had opened, shown as missing forever."""
    repo, worktree, env = workspace
    stub, calls = tmp_path / "bin/orca", tmp_path / "orca-calls"
    stub.write_text(ORCA)
    stub.chmod(0o755)
    env.update(PLOT_SESSION_ORCA=str(stub), ORCA_CALLS=str(calls), ORCA_REPO=str(repo.resolve()))
    result = invoke(worktree)
    assert result.returncode == 0, result.stderr
    asked = [json.loads(line) for line in calls.read_text().splitlines()]
    selector = ["--worktree", f"id:repo-1::{worktree.resolve()}"]
    assert ["worktree", "rm", *selector, "--force"] in asked
    assert not worktree.exists() and "sidebar" not in result.stderr
    assert git(repo, "worktree", "list", "--porcelain").count("worktree ") == 1
    assert git(repo, "branch", "--list", "scratch").strip() == "scratch"


def test_locked_service_actions_do_not_leave_a_ghost_worktree(workspace, invoke, tmp_path):
    repo, worktree, _ = workspace
    sibling = worktree.parent / "sibling"
    sibling.mkdir()
    (sibling / "kept").write_text("outside bytes")
    sibling.chmod(0o555)
    (worktree / ".claude/service-actions").chmod(0o755)
    (worktree / ".claude/service-actions/outside").symlink_to(sibling)
    (worktree / ".claude/service-actions").chmod(0o555)
    try:
        result = invoke(worktree, "--force")
        assert result.returncode == 0, result.stderr
        assert not worktree.exists()
        assert git(repo, "worktree", "list", "--porcelain").count("worktree ") == 1
        assert git(repo, "branch", "--list", "scratch").strip() == "scratch"
        assert stat.S_IMODE(sibling.stat().st_mode) == 0o555
        assert (sibling / "kept").read_text() == "outside bytes"
    finally:
        sibling.chmod(0o755)


def test_read_only_delivered_skills_do_not_block_removal(workspace, invoke):
    """Bug: read-only delivered skill folders make Git's removal fail after it dropped the
    worktree metadata, and the session then sees a permission menu."""
    repo, worktree, _ = workspace
    for native in (".claude", ".agents"):
        skill = worktree / native / "skills/sow"
        skill.mkdir(parents=True, exist_ok=True)
        (skill / "SKILL.md").write_text("delivered")
        (skill / "SKILL.md").chmod(0o444)
        skill.chmod(0o555)
        skill.parent.chmod(0o555)
    result = invoke(worktree)
    assert result.returncode == 0, result.stderr
    assert not worktree.exists()
    assert git(repo, "worktree", "list", "--porcelain").count("worktree ") == 1


def test_stale_git_link_requires_confirmation_then_is_removed(workspace, invoke, snapshot):
    repo, worktree, env = workspace
    link = (worktree / ".git").read_text()
    failed = subprocess.run(
        ["git", "-C", str(repo), "worktree", "remove", str(worktree)],
        env=env,
        capture_output=True,
        text=True,
        timeout=30,
    )
    assert failed.returncode != 0 and not (repo / ".git/worktrees/scratch").exists()
    # Git deletes in directory listing order, so the link survives only when it lists late.
    (worktree / ".git").write_text(link)
    before = snapshot(worktree)
    refused = invoke(worktree)
    assert refused.returncode != 0 and snapshot(worktree) == before
    assert len(refused.stderr.splitlines()) == 1
    retry = shlex.split(refused.stderr.split("run: ", 1)[1])
    assert retry[-1] == "--force" and "workspace-remove" in retry
    removed = subprocess.run(retry, env=env, capture_output=True, text=True, timeout=30)
    assert removed.returncode == 0, removed.stderr
    assert not worktree.exists()


def test_ancestor_alias_does_not_hide_registration_or_dirty_work(workspace, invoke, tmp_path):
    repo, worktree, _ = workspace
    alias = tmp_path / "alias"
    alias.symlink_to(repo, target_is_directory=True)
    target = alias / ".worktrees/scratch"
    (worktree / "README.md").write_text("unshipped bytes\n")
    refused = invoke(target)
    assert refused.returncode != 0 and "uncommitted" in refused.stderr
    assert '"README.md"' in refused.stderr
    git(worktree, "restore", "README.md")
    removed = invoke(target)
    assert removed.returncode == 0, removed.stderr
    assert not worktree.exists()


def test_linkless_locked_registration_survives_even_force(workspace, invoke, snapshot):
    repo, worktree, _ = workspace
    git(repo, "worktree", "lock", str(worktree))
    (worktree / ".git").unlink()
    (worktree / "README.md").write_text("unsaved work\n")
    before = snapshot(worktree)
    result = invoke(worktree, "--force")
    assert result.returncode != 0 and snapshot(worktree) == before
    assert "locked" in git(repo, "worktree", "list", "--porcelain")
    assert str(worktree) in git(repo, "worktree", "list")


def test_quoted_leftover_retry_is_an_executable_exact_command(workspace, invoke):
    _, worktree, env = workspace
    target = worktree.parent / "retired ' directory"
    target.mkdir()
    result = invoke(target)
    assert result.returncode != 0, result.stdout
    argv = shlex.split(result.stderr.split("run: ", 1)[1])
    assert str(target) in argv
    removed = subprocess.run(argv, env=env, capture_output=True, text=True, timeout=30)
    assert removed.returncode == 0 and not target.exists(), removed.stderr


def test_linkless_registered_workspace_names_repair_and_retries_safely(workspace, invoke, snapshot):
    """Bug: a refused linkless worktree gave only prune as an apparent recovery, losing claims."""
    repo, worktree, _ = workspace
    (worktree / ".git").unlink()
    before = snapshot(worktree)
    result = invoke(worktree, "--force")
    assert result.returncode != 0 and snapshot(worktree) == before
    command = shlex.split(result.stderr.split("repair with: ", 1)[1].strip())
    assert command == ["git", "-C", str(repo), "worktree", "repair"]
    repaired = subprocess.run(command, capture_output=True, text=True, timeout=30)
    assert repaired.returncode == 0 and (worktree / ".git").is_file(), repaired.stderr
    removed = invoke(worktree)
    assert removed.returncode == 0 and not worktree.exists(), removed.stderr


def test_a_deinitialized_submodule_database_in_the_metadata_guards_its_only_commit(
    workspace, invoke
):
    """Bug: a submodule database in the workspace's Git metadata outside its modules folder lost
    its only commit once the submodule's deinit removed the .git link that named it."""
    _, worktree, _ = workspace
    database = _deinitialized(worktree)
    _commit(worktree / "sub", "README.md", "keep me\n")
    _deinit(worktree / "sub")
    result = invoke(worktree)
    assert result.returncode != 0 and '"subdb"' in result.stderr, result.stderr
    assert database.is_dir()


@pytest.mark.parametrize("force", [False, True])
def test_a_deinitialized_submodule_database_serving_a_worktree_outside_refuses(
    workspace, invoke, force
):
    """Bug: removal deleted a metadata submodule database whose linked worktree outside held
    staged work, also under --force."""
    _, worktree, _ = workspace
    database = _deinitialized(worktree)
    outside = worktree.parent.parent.parent / "outside"
    git(worktree / "sub", "worktree", "add", "-q", "--detach", str(outside))
    (outside / "README.md").write_text("staged only\n")
    git(outside, "add", "README.md")
    _deinit(worktree / "sub")
    result = invoke(worktree, *(["--force"] if force else []))
    assert result.returncode != 0 and "nested linked worktree" in result.stderr, result.stderr
    assert git(outside, "diff", "--cached", "--name-only").strip() == "README.md"
    assert database.is_dir()


@pytest.mark.parametrize("force", [False, True])
def test_a_separate_database_in_the_metadata_serving_a_checkout_outside_refuses(
    workspace, invoke, force
):
    """Bug: removal deleted a database in the workspace's Git metadata that a clone outside made
    with --separate-git-dir, which broke the clean clone and lost its staged draft under --force."""
    _, worktree, _ = workspace
    inner, outside = (worktree.parent.parent.parent / name for name in ("inner", "outside"))
    _commit(git_init(inner), "README.md", "inner\n")
    database = Path(git(worktree, "rev-parse", "--absolute-git-dir").strip()) / "outdb"
    git(inner, "clone", "-q", "--separate-git-dir", str(database), str(inner), str(outside))
    if force:
        (outside / "README.md").write_text("staged only\n")
        git(outside, "add", "README.md")
    result = invoke(worktree, *(["--force"] if force else []))
    assert result.returncode != 0 and str(database) in result.stderr, result.stderr
    assert git(outside, "status", "--porcelain").startswith("M " if force else "")


@pytest.mark.parametrize("force", [False, True])
def test_a_bare_database_in_the_metadata_without_head_keeps_its_worktree_outside(
    workspace, invoke, force
):
    """Bug: a bare database in the workspace's Git metadata that lost its HEAD file and its refs
    was not seen, so removal deleted the staged draft of its linked worktree outside."""
    _, worktree, _ = workspace
    inner, outside = (worktree.parent.parent.parent / name for name in ("inner", "outside"))
    _commit(git_init(inner), "README.md", "inner\n")
    database = Path(git(worktree, "rev-parse", "--absolute-git-dir").strip()) / "bare.git"
    git(inner, "clone", "-q", "--bare", str(inner), str(database))
    git(inner, f"--git-dir={database}", "worktree", "add", "-q", "--detach", str(outside))
    (outside / "README.md").write_text("staged only\n")
    git(outside, "add", "README.md")
    drop_head_and_refs(database)
    result = invoke(worktree, *(["--force"] if force else []))
    assert result.returncode != 0, result.stderr
    assert (outside / ".git").is_file() and (database / "worktrees").is_dir()
    index = database / "worktrees" / "outside" / "index"
    assert b"README.md" in index.read_bytes()


def _metadata_mirror(worktree):
    """A clone of a fresh repository, bare in the workspace's per-worktree Git metadata."""
    inner = git_init(worktree.parent.parent.parent / "inner")
    _commit(inner, "README.md", "inner\n")
    mirror = Path(git(worktree, "rev-parse", "--absolute-git-dir").strip()) / "mirror.git"
    git(inner, "clone", "-q", "--bare", str(inner), str(mirror))
    return inner, mirror


@pytest.mark.parametrize("force", [False, True])
def test_a_database_nested_in_a_metadata_mirror_keeps_its_checkout_outside(
    workspace, invoke, force
):
    """Bug: discovery stopped at a bare mirror in the workspace's Git metadata, so removal deleted
    the index of a clone outside whose separate database sat inside that mirror."""
    _, worktree, _ = workspace
    inner, mirror = _metadata_mirror(worktree)
    outside = worktree.parent.parent.parent / "outside"
    nested = mirror / "nested"
    git(inner, "clone", "-q", "--separate-git-dir", str(nested), str(inner), str(outside))
    (outside / "README.md").write_text("staged only\n")
    git(outside, "add", "README.md")
    result = invoke(worktree, *(["--force"] if force else []))
    named = str(nested) if force else '"mirror.git/nested"'
    assert result.returncode != 0 and named in result.stderr, result.stderr
    assert git(outside, "diff", "--cached", "--name-only").strip() == "README.md"


def test_a_headless_metadata_mirror_keeps_its_packed_stash(workspace, invoke):
    """Bug: a bare mirror in the workspace's Git metadata that lost its HEAD file and kept only a
    packed stash was not seen as a database, so removal deleted the stash without --force."""
    _, worktree, _ = workspace
    _, mirror = _metadata_mirror(worktree)
    git(mirror, "update-ref", "refs/stash", "HEAD")
    git(mirror, "pack-refs", "--all", "--prune")
    (mirror / "HEAD").unlink()
    result = invoke(worktree)
    assert result.returncode != 0 and "mirror.git" in result.stderr, result.stderr
    assert "refs/stash" in (mirror / "packed-refs").read_text()


@pytest.mark.parametrize("force", [False, True])
@pytest.mark.parametrize("name", ["a", "sub/a"])
def test_an_unregistered_database_in_the_metadata_modules_keeps_its_checkout_outside(
    workspace, invoke, force, name
):
    """Bug: every database in the workspace's modules folder, and then every one below a
    registered submodule's database, counted as its own submodule, so forced removal deleted the
    index of a clone outside whose separate database sat there."""
    _, worktree, _ = workspace
    inner, outside = (worktree.parent.parent.parent / name for name in ("inner", "outside"))
    _commit(git_init(inner), "README.md", "inner\n")
    (worktree / ".gitmodules").write_text('[submodule "sub"]\n\tpath = sub\n')
    modules = Path(git(worktree, "rev-parse", "--absolute-git-dir").strip()) / "modules"
    (modules / name).parent.mkdir(parents=True)
    git(inner, "clone", "-q", "--separate-git-dir", str(modules / name), str(inner), str(outside))
    (outside / "README.md").write_text("staged only\n")
    git(outside, "add", "README.md")
    (outside / "README.md").write_text("working copy\n")
    result = invoke(worktree, *(["--force"] if force else []))
    assert result.returncode != 0, result.stderr
    assert git(outside, "diff", "--cached", "--name-only").strip() == "README.md"


def test_a_nested_checkout_whose_database_sits_in_the_modules_keeps_its_index(workspace, invoke):
    """Bug: --force counted a database's place in the modules folder as the workspace's
    registration, so it deleted the index of an independent nested checkout whose database sat
    there."""
    _, worktree, _ = workspace
    inner, nested = worktree.parent.parent.parent / "inner", worktree / "nested"
    _commit(git_init(inner), "README.md", "inner\n")
    modules = Path(git(worktree, "rev-parse", "--absolute-git-dir").strip()) / "modules"
    modules.mkdir()
    git(inner, "clone", "-q", "--separate-git-dir", str(modules / "a"), str(inner), str(nested))
    (nested / "README.md").write_text("staged only\n")
    git(nested, "add", "README.md")
    (nested / "README.md").write_text("inner\n")
    result = invoke(worktree, "--force")
    assert result.returncode != 0 and "uncommitted changes" in result.stderr, result.stderr
    assert (nested / ".git").is_file()
    assert git(nested, "diff", "--cached", "--name-only").strip() == "README.md"


@pytest.mark.parametrize("force", [False, True])
@pytest.mark.parametrize("undeclared", [False, True])
@pytest.mark.parametrize("levels", [1, 2])
def test_a_deinitialized_child_of_a_submodule_lets_removal_run(
    workspace, invoke, force, undeclared, levels
):
    """Bug: only the workspace's own registrations counted, so the database a submodule's
    deinitialized child left in its modules folder refused removal of a clean workspace as one
    that may serve a checkout outside, also once the submodule's deinit followed. One no
    .gitmodules declares still does."""
    _, worktree, _ = workspace
    root = worktree.parent.parent.parent
    _commit(git_init(root / "child"), "README.md", "child\n")
    _commit(inner := git_init(root / "inner"), "README.md", "inner\n")
    allow = ("-c", "protocol.file.allow=always")
    git(inner, *allow, "submodule", "add", "-q", str(root / "child"), "child")
    git(inner, "commit", "-qm", "Add a child")
    git(worktree, *allow, "submodule", "add", "-q", str(inner), "sub")
    git(worktree, *allow, "submodule", "update", "-q", "--init", "--recursive")
    git(worktree, "commit", "-qm", "Add a submodule")
    database = Path(git(worktree / "sub", "rev-parse", "--absolute-git-dir").strip())
    git(worktree / "sub", "submodule", "deinit", "-q", "child")
    if levels == 2:
        git(worktree, "submodule", "deinit", "-q", "sub")
    assert git(worktree, "status", "--porcelain").strip() == ""
    if undeclared:
        separate = ("--separate-git-dir", str(database / "modules/other"))
        git(inner, "clone", "-q", *separate, str(inner), str(root / "outside"))
    result = invoke(worktree, *(["--force"] if force else []))
    if undeclared:
        assert result.returncode != 0 and "modules/other" in result.stderr, result.stderr
        assert (root / "outside/.git").is_file() and worktree.exists()
    else:
        assert result.returncode == 0 and not worktree.exists(), result.stderr


def test_a_submodule_name_that_leaves_the_modules_folder_declares_no_database(workspace, invoke):
    """A name in .gitmodules that climbs out of the modules folder must not make another
    database in the metadata the workspace's own, or forced removal deletes its checkout's index."""
    _, worktree, _ = workspace
    inner, outside = (worktree.parent.parent.parent / name for name in ("inner", "outside"))
    _commit(git_init(inner), "README.md", "inner\n")
    (worktree / ".gitmodules").write_text('[submodule "../escaped"]\n\tpath = sub\n')
    metadata = Path(git(worktree, "rev-parse", "--absolute-git-dir").strip())
    git(
        inner,
        "clone",
        "-q",
        "--separate-git-dir",
        str(metadata / "escaped"),
        str(inner),
        str(outside),
    )
    (outside / "README.md").write_text("staged only\n")
    git(outside, "add", "README.md")
    result = invoke(worktree, "--force")
    assert result.returncode != 0 and "escaped" in result.stderr, result.stderr
    assert git(outside, "diff", "--cached", "--name-only").strip() == "README.md"
