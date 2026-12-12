"""Removal passes over what the launcher delivered under its roots and nothing else."""

import json
import os
from pathlib import Path
import shlex

import pytest

from slopmeister.session.verify import snapshot as delivery_snapshot
from tests.support.repos import git


def _commit(worktree: Path, *names: str) -> None:
    git(worktree, "add", *names)
    git(worktree, "commit", "-qm", "Add " + " ".join(names))


@pytest.mark.parametrize(
    ("flag", "later", "removed"),
    [("--skip-worktree", None, True), ("--skip-worktree", "edited\n", False)]
    + [("--assume-unchanged", None, False)],
)
def test_only_a_delivered_copy_may_differ_under_skip_worktree(
    workspace, invoke, flag, later, removed
):
    """Bug: the launcher's delivered copy blocks removal, or its record hides later work."""
    repo, worktree, _ = workspace
    git(worktree, "update-index", flag, "README.md")
    (worktree / "README.md").write_text("delivered copy\n")
    state = repo / ".git/worktrees/scratch/slopmeister-config/state.json"
    saved = json.loads(state.read_text())
    files = {**saved["files"], **delivery_snapshot(worktree, ["README.md"])}
    state.write_text(json.dumps({**saved, "roots": ["README.md"], "files": files}))
    if later:
        (worktree / "README.md").write_text(later)
    result = invoke(worktree)
    assert (result.returncode == 0) is removed and worktree.exists() is not removed, result.stderr


@pytest.mark.parametrize(("edited", "removed"), [(True, False), (False, True)])
def test_a_delivered_root_hides_only_what_the_launcher_delivered(
    workspace, invoke, edited, removed
):
    """Bug: a tracked helper under a delivered root loses its edit without --force."""
    repo, worktree, _ = workspace
    (worktree / "tools").mkdir()
    (worktree / "tools/helper").write_text("helper\n")
    _commit(worktree, "tools")
    git(worktree, "update-index", "--skip-worktree", "tools/helper")
    state = repo / ".git/worktrees/scratch/slopmeister-config/state.json"
    state.write_text(json.dumps({**json.loads(state.read_text()), "roots": ["tools"]}))
    if edited:
        (worktree / "tools/helper").write_text("edited helper\n")
    else:
        (worktree / "tools/helper").unlink()
    result = invoke(worktree)
    assert (result.returncode == 0) is removed and worktree.exists() is not removed, result.stderr
    assert removed or '"tools/helper"' in result.stderr


def _deliver_folder(worktree: Path) -> None:
    """Replace a tracked `skills` link with a delivered folder, as the launcher does."""
    (worktree / "shared").mkdir()
    (worktree / "shared/SKILL.md").write_text("source\n")
    os.symlink("shared", worktree / "skills")
    _commit(worktree, "shared", "skills")
    git(worktree, "update-index", "--skip-worktree", "skills")
    (worktree / "skills").unlink()
    # A known mode, because the check runner creates folders under umask 077.
    (worktree / "skills").mkdir()
    (worktree / "skills").chmod(0o755)
    (worktree / "skills/SKILL.md").write_text("delivered\n")


@pytest.mark.parametrize(
    ("record", "beside", "removed"),
    [("kept", False, True), ("unrecorded", False, False), ("changed", False, False)]
    + [("deleted", False, False), ("kept", True, False)],
)
def test_a_delivered_folder_over_a_tracked_link_passes_only_with_its_recorded_mode(
    workspace, invoke, record, beside, removed
):
    """Bug: the launcher's skills folder over the tracked skills link reads as uncommitted work,
    so every launcher-prepared worktree refuses its own removal."""
    repo, worktree, _ = workspace
    _deliver_folder(worktree)
    state = repo / ".git/worktrees/scratch/slopmeister-config/state.json"
    saved = json.loads(state.read_text())
    files = {**saved["files"], **delivery_snapshot(worktree, ["skills"])}
    if record == "unrecorded":
        del files["skills"]
    state.write_text(json.dumps({**saved, "roots": ["skills"], "files": files}))
    if record == "changed":
        (worktree / "skills").chmod(0o700)
    if record == "deleted":
        (worktree / "skills/SKILL.md").unlink()
        (worktree / "skills").rmdir()
    if beside:
        (worktree / "README.md").write_text("keep me\n")
    result = invoke(worktree)
    assert (result.returncode == 0) is removed and worktree.exists() is not removed, result.stderr
    if not removed:
        assert ('"README.md"' if beside else '"skills"') in result.stderr, result.stderr
        assert beside is ('"skills"' not in result.stderr)


@pytest.mark.parametrize(
    "owner", ["this", "other-repository", "unknown", "no-inbox", "failed-takeover"]
)
def test_removal_deletes_only_the_saved_inbox_of_its_own_worker(workspace, invoke, tmp_path, owner):
    """State files carry only the task name, which workers of two repositories can share."""
    _, worktree, env = workspace
    state = tmp_path / "launcher"
    state.mkdir()
    env["PLOT_SESSION_STATE_DIR"] = str(state)
    launched = (
        worktree if owner in ("this", "failed-takeover") else tmp_path / "other/.worktrees/scratch"
    )
    command = "tool\n" if owner == "unknown" else f"cd {shlex.quote(str(launched))} && exec tool\n"
    if owner != "no-inbox":
        (state / "scratch.command").write_text(command)
        (state / "scratch.run").write_text("run_old\n")
    if owner == "failed-takeover":
        # The redispatch replaced the command, but its inbox setup never replaced the inbox.
        os.utime(state / "scratch.run", (1, 1))
    result = invoke(worktree)
    assert result.returncode == 0 and not worktree.exists(), result.stderr
    assert (state / "scratch.run").exists() is (owner not in ("this", "no-inbox"))
    assert "saved inbox" not in result.stderr
