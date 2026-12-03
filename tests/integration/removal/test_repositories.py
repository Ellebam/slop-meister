"""An entire session is checked before its first companion is removed."""

import subprocess

import pytest

from tests.integration.launch.helpers import CLI, declare, executable, launch, machine, target
from tests.support.repos import git


def test_dirty_companion_preserves_the_set_then_clean_removal_unregisters_it(tmp_path):
    world = machine(tmp_path)
    declare(tmp_path / "plots", "example-app", "committed")
    sources = [target(tmp_path / name) for name in ("entry", "service")]
    for repo in sources:
        (repo / "subject.txt").write_text("saved\n")
        git(repo, "add", "subject.txt")
        git(repo, "commit", "-qm", "Seed input")
    launch(
        world, str(sources[0]), "example-app", "example-app-clean", "--repository", str(sources[1])
    )
    executable(tmp_path / "bin/ps", "#!/bin/sh\nexit 0\n")
    primary = sources[0] / ".worktrees/example-app-clean"
    companion = primary / ".slopmeister-repos/service"
    (companion / "subject.txt").write_text("unsaved\n")
    argv = [str(CLI), "workspace-remove", str(primary)]
    refused = subprocess.run(argv, env=world.env, capture_output=True, text=True, timeout=30)
    assert refused.returncode != 0 and "uncommitted work" in refused.stderr
    assert primary.is_dir() and (companion / "subject.txt").read_text() == "unsaved\n"
    git(companion, "restore", "subject.txt")
    removed = subprocess.run(argv, env=world.env, capture_output=True, text=True, timeout=30)
    assert removed.returncode == 0, removed.stdout + removed.stderr
    assert not primary.exists()
    for repo in sources:
        assert "example-app-clean" not in git(repo, "worktree", "list")
        assert git(repo, "rev-parse", "--verify", "refs/heads/example-app-clean")


def _session(tmp_path):
    world = machine(tmp_path)
    declare(tmp_path / "plots", "example-app", "committed")
    sources = [target(tmp_path / name) for name in ("entry", "service")]
    launch(
        world, str(sources[0]), "example-app", "example-app-clean", "--repository", str(sources[1])
    )
    executable(tmp_path / "bin/ps", "#!/bin/sh\nexit 0\n")
    return world, sources, sources[0] / ".worktrees/example-app-clean"


def _remove(world, primary):
    argv = [str(CLI), "workspace-remove", str(primary), "--force"]
    return subprocess.run(argv, env=world.env, capture_output=True, text=True, timeout=30)


def test_own_companion_on_another_branch_with_read_only_skills_is_removed(tmp_path):
    """Bug: a companion switched to another branch, or with read-only delivered skill folders,
    made removal refuse until the worker removed it by hand from its main checkout."""
    world, sources, primary = _session(tmp_path)
    companion = primary / ".slopmeister-repos/service"
    git(companion, "switch", "-qc", "feature")
    for native in (".claude", ".agents"):
        skills = companion / native / "skills"
        for path in sorted(skills.rglob("*"), reverse=True):
            path.chmod(0o555 if path.is_dir() else 0o444)
        skills.chmod(0o555)
    removed = _remove(world, primary)
    assert removed.returncode == 0, removed.stdout + removed.stderr
    assert f"companion removed: {companion}" in removed.stdout
    assert not primary.exists()
    assert git(sources[1], "worktree", "list", "--porcelain").count("worktree ") == 1
    assert git(sources[1], "rev-parse", "--verify", "refs/heads/feature")


def test_foreign_worktree_among_companions_stops_removal(tmp_path):
    """A nested worktree that this session did not create is kept with its owner's record."""
    world, _, primary = _session(tmp_path)
    foreign = target(tmp_path / "foreign")
    nested = primary / ".slopmeister-repos/foreign"
    git(foreign, "worktree", "add", "-q", "-b", "foreign", str(nested))
    refused = _remove(world, primary)
    assert refused.returncode != 0
    assert f"nested linked worktree {nested}, remove it separately" in refused.stderr
    assert (primary / ".slopmeister-repos/service").is_dir() and nested.is_dir()
    assert str(nested) in git(foreign, "worktree", "list")


def test_recorded_companion_without_its_git_link_stops_removal(tmp_path):
    """Bug: a recorded companion that lost its Git link was deleted with its unsaved work."""
    world, sources, primary = _session(tmp_path)
    companion = primary / ".slopmeister-repos/service"
    (companion / ".git").unlink()
    (companion / "work.txt").write_text("unsaved\n")
    refused = _remove(world, primary)
    assert refused.returncode != 0
    assert f"recorded companion {companion} no longer names this session" in refused.stderr
    assert (companion / "work.txt").read_text() == "unsaved\n"
    assert str(companion) in git(sources[1], "worktree", "list")


def test_forced_retry_removes_a_companion_with_an_edited_submodule(tmp_path):
    """Bug: the forced retry that a companion's submodule edit names refused again, because the
    primary's nested walk checked the companion's submodule a second time without --force."""
    world, sources, primary = _session(tmp_path)
    companion = primary / ".slopmeister-repos/service"
    inner = target(tmp_path / "inner")
    (inner / "lib.txt").write_text("saved\n")
    git(inner, "add", "lib.txt")
    git(inner, "commit", "-qm", "Seed input")
    git(companion, "-c", "protocol.file.allow=always", "submodule", "add", "-q", str(inner), "lib")
    git(companion, "commit", "-qm", "Add a submodule")
    edited = companion / "lib/lib.txt"
    edited.write_text("unsaved\n")
    argv = [str(CLI), "workspace-remove", str(primary)]
    refused = subprocess.run(argv, env=world.env, capture_output=True, text=True, timeout=30)
    assert refused.returncode != 0 and edited.read_text() == "unsaved\n", refused.stderr
    removed = _remove(world, primary)
    assert removed.returncode == 0, removed.stdout + removed.stderr
    assert not primary.exists()


def _unregister(sources, companion):
    (companion / ".git").unlink()
    git(sources[1], "worktree", "prune")
    assert str(companion) not in git(sources[1], "worktree", "list")


@pytest.mark.parametrize("stale", [False, True])
def test_forced_removal_skips_a_recorded_companion_git_no_longer_registers(tmp_path, stale):
    """Bug: a recorded companion that Git had unregistered refused forced removal with a repair
    hint that cannot help, so the workspace was removed by hand around every check. The nested
    walk also refused the stale link that the companion kept."""
    world, sources, primary = _session(tmp_path)
    companion = primary / ".slopmeister-repos/service"
    link = (companion / ".git").read_text()
    _unregister(sources, companion)
    if stale:
        (companion / ".git").write_text(link)
    (companion / ".claude/skills").chmod(0o555)
    argv = [str(CLI), "workspace-remove", str(primary)]
    refused = subprocess.run(argv, env=world.env, capture_output=True, text=True, timeout=30)
    assert refused.returncode != 0
    assert f"recorded companion {companion} is no longer a Git worktree" in refused.stderr
    assert (companion / ".claude/skills").is_dir()
    removed = _remove(world, primary)
    assert removed.returncode == 0, removed.stdout + removed.stderr
    assert not primary.exists()
    for repo in sources:
        assert git(repo, "rev-parse", "--verify", "refs/heads/example-app-clean")


def test_forced_removal_keeps_a_repository_that_replaced_a_stale_companion(tmp_path):
    """A clone at the recorded path is not the session's own, so its commits stay."""
    world, sources, primary = _session(tmp_path)
    companion = primary / ".slopmeister-repos/service"
    _unregister(sources, companion)
    git(companion, "init", "-q")
    refused = _remove(world, primary)
    assert refused.returncode != 0
    assert f"recorded companion {companion} no longer names this session" in refused.stderr
    assert (companion / ".git").is_dir()


def test_forced_removal_keeps_a_worktree_whose_link_ends_in_whitespace(tmp_path):
    """Git trims only the line ending of a link, so a stripped path would miss a live target."""
    world, sources, primary = _session(tmp_path)
    companion = primary / ".slopmeister-repos/service"
    _unregister(sources, companion)
    foreign = target(tmp_path / "foreign")
    git(foreign, "worktree", "add", "-q", "-b", "theirs", str(tmp_path / "theirs\xa0"))
    (companion / ".git").write_text(f"gitdir: {foreign}/.git/worktrees/theirs\xa0\n")
    (companion / "unsaved.txt").write_text("theirs\n")
    refused = _remove(world, primary)
    assert refused.returncode != 0
    assert f"recorded companion {companion} no longer names this session" in refused.stderr
    assert (companion / "unsaved.txt").read_text() == "theirs\n"
