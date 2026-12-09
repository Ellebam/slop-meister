"""agy and OpenCode sessions take companions that hold none of their own rules files."""

from pathlib import Path
import shutil
import subprocess

import pytest

from slopmeister.session import repositories as saved
from tests.integration.launch.helpers import CLI, launch, target
from tests.integration.launch.test_agy import world_with_agy
from tests.support.opencode_fake import launch_world
from tests.support.repos import git


def _add(world, primary: Path, source: Path) -> subprocess.CompletedProcess:
    command = [str(CLI), "repository", "add", "--workspace", str(primary), "--repo", str(source)]
    return subprocess.run(command, env=world.env, capture_output=True, text=True, timeout=60)


def _clone_behind_default(tmp_path: Path, added: str) -> Path:
    """A checkout whose fetched default branch has a file its own HEAD lacks."""
    upstream = target(tmp_path / "upstream")
    origin, clone = tmp_path / "origin.git", tmp_path / "service"
    git(upstream, "clone", "--bare", ".", str(origin))
    git(upstream, "clone", str(origin), str(clone))
    (upstream / added).write_text("{}\n")
    git(upstream, "add", added)
    git(upstream, "commit", "-qm", "Add foreign rules")
    git(upstream, "push", str(origin), "main")
    assert not (clone / added).exists()
    return clone


@pytest.mark.parametrize(("tool", "foreign"), [("agy", "GEMINI.md"), ("opencode", "opencode.json")])
def test_agy_and_opencode_sessions_take_companions_without_foreign_rules(tmp_path, tool, foreign):
    """Bug: agy and OpenCode refused every companion. A companion sits inside the workspace, so
    its own rules file would reach the worker, and the fetched default branch is what the
    companion gets, not the local checkout."""
    if tool == "agy":
        world, repo = world_with_agy(tmp_path)
    else:
        world, repo = launch_world(tmp_path, "#!/bin/sh\nexit 0\n")
    second, third = target(tmp_path / "second"), target(tmp_path / "third")
    launch(
        world,
        str(repo),
        "example-client",
        "example-client-x",
        "--tool",
        tool,
        "--repository",
        str(second),
    )
    primary = repo / ".worktrees/example-client-x"
    added = _add(world, primary, third)
    assert added.returncode == 0, added.stdout + added.stderr
    # A case variant reaches the tool through the rules path on a case-insensitive filesystem.
    service = _clone_behind_default(tmp_path, foreign.swapcase())
    refused = _add(world, primary, service)
    assert refused.returncode == 1
    assert f"{tool} would also load {foreign} from companion {service}" in refused.stdout
    assert not (primary / ".slopmeister-repos/service").exists()
    names = [Path(row["worktree"]).name for row in saved.members(primary)]
    assert names == ["example-client-x", "second", "third"]
    companion = primary / ".slopmeister-repos/second"
    (companion / foreign).write_text("{}\n")
    redispatch = launch(
        world,
        str(repo),
        "example-client",
        "example-client-x",
        "--redispatch",
        "--tool",
        tool,
        ok=False,
    )
    assert f"would also load {foreign} from {companion}" in redispatch.stderr
    (companion / foreign).unlink()
    (primary / foreign).write_text("{}\n")
    redispatch = launch(
        world,
        str(repo),
        "example-client",
        "example-client-x",
        "--redispatch",
        "--tool",
        tool,
        ok=False,
    )
    assert f"would also load {foreign} from {primary}" in redispatch.stderr


def test_agy_launch_refuses_a_foreign_companion_before_preparing_anything(tmp_path):
    """Bug: the refusal came after the primary worktree was prepared, so a failed launch left a
    worktree and branch without a worker to clean up by hand."""
    world, repo = world_with_agy(tmp_path)
    second = target(tmp_path / "second")
    (second / "GEMINI.md").write_text("{}\n")
    git(second, "add", "GEMINI.md")
    git(second, "commit", "-qm", "Add foreign rules")
    args = ("example-client", "example-client-x", "--tool", "agy", "--repository", str(second))
    refused = launch(world, str(repo), *args, ok=False)
    assert f"agy would also load GEMINI.md from companion {second}" in refused.stderr
    assert not (repo / ".worktrees/example-client-x").exists()
    assert not git(repo, "for-each-ref", "refs/heads/example-client-x").strip()


def test_a_fresh_launch_checks_companions_for_its_own_tool_not_a_stale_identity(tmp_path):
    """Bug: a harvested agy session keeps its launch identity, so a later Claude launch under the
    same name refused a companion that only agy reads and left its new worktree behind."""
    world, repo = world_with_agy(tmp_path)
    launch(world, str(repo), "example-client", "example-client-x", "--tool", "agy")
    # Harvest removes the worktree, whose delivered skill copies are read-only.
    subprocess.run(["chmod", "-R", "u+w", str(repo / ".worktrees/example-client-x")], check=True)
    shutil.rmtree(repo / ".worktrees/example-client-x")
    git(repo, "worktree", "prune")
    git(repo, "branch", "-D", "example-client-x")
    second = target(tmp_path / "second")
    (second / "GEMINI.md").write_text("{}\n")
    git(second, "add", "GEMINI.md")
    git(second, "commit", "-qm", "Add agy rules")
    launch(world, str(repo), "example-client", "example-client-x", "--repository", str(second))
    assert (repo / ".worktrees/example-client-x/.slopmeister-repos/second/GEMINI.md").is_file()


@pytest.mark.parametrize("tool", ["agy", "opencode"])
def test_redispatch_of_a_missing_worktree_refuses_without_a_traceback(tmp_path, tool):
    """Bug: the companion check read the repository list of a worktree that did not exist, and
    Git's error escaped as a traceback instead of the launcher's refusal."""
    if tool == "agy":
        world, repo = world_with_agy(tmp_path)
    else:
        world, repo = launch_world(tmp_path, "#!/bin/sh\nexit 0\n")
    refused = launch(
        world,
        str(repo),
        "example-client",
        "example-client-none",
        "--redispatch",
        "--tool",
        tool,
        ok=False,
    )
    assert "Traceback" not in refused.stderr
    assert "existing workspace not found" in refused.stderr
