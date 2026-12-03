"""Retired dispatcher trees use the same deletion without admitting arbitrary roots."""

import json
from pathlib import Path

import pytest

from slopmeister.install.workspace import lock_service_actions
from tests.integration.install.installer_helpers import environment, install
from tests.support.removal_orca import ORCA
from tests.support.repos import git


def test_directory_session_is_removed_with_its_notes(workspace, invoke, tmp_path):
    """Bug: a retired directory session waits on a forced removal for its own notes."""
    _, _, env = workspace
    session = Path(env["PLOT_SESSION_ROOT"]) / "notes"
    install(environment(tmp_path), "--directory", "example-notes", str(session))
    (session / "worker-NOTES.md").write_text("retain this decision\n")
    result = invoke(session)
    assert result.returncode == 0 and not session.exists(), result.stderr


@pytest.mark.parametrize("closed", [False, True])
def test_directory_session_leaves_orca_with_its_folder(workspace, invoke, tmp_path, closed):
    """Bug: a removed directory session stayed in Orca's sidebar as its own folder workspace."""
    _, _, env = workspace
    session = Path(env["PLOT_SESSION_ROOT"]) / "folder"
    install(environment(tmp_path), "--directory", "example-notes", str(session))
    stub, calls = tmp_path / "bin/orca", tmp_path / "orca-calls"
    stub.write_text(ORCA)
    stub.chmod(0o755)
    env.update(PLOT_SESSION_ORCA=str(stub), ORCA_CALLS=str(calls), ORCA_REPO=str(session.resolve()))
    if closed:
        env["ORCA_CLOSED"] = "1"
    result = invoke(session)
    assert result.returncode == 0 and not session.exists(), result.stderr
    asked = [json.loads(line) for line in calls.read_text().splitlines()]
    dropped = ["project", "setup-delete", "--setup", "repo-1", "--force"] in asked
    assert dropped is not closed
    assert ("stays in Orca's sidebar" in result.stderr) is closed


def test_untouched_directory_and_disposable_caches_need_no_force(workspace, invoke, tmp_path):
    _, _, env = workspace
    session = Path(env["PLOT_SESSION_ROOT"]) / "empty"
    install(environment(tmp_path), "--directory", "example-notes", str(session))
    (session / "empty-NOTES.md").touch()
    cache = session / ".venv/lib/cache"
    cache.parent.mkdir(parents=True)
    cache.write_text("rebuildable\n")
    result = invoke(session)
    assert result.returncode == 0 and not session.exists(), result.stderr


def test_locked_dispatcher_tree_does_not_survive_removal(workspace, invoke):
    _, _, env = workspace
    retired = Path(env["PLOT_SESSION_ROOT"]) / "retired"
    for native in (".claude", ".codex"):
        action = retired / native / "service-actions/jira-read"
        action.mkdir(parents=True)
        (action / "entry.py").touch()
    lock_service_actions(retired, True)
    result = invoke(retired, "--force")
    assert result.returncode == 0 and not retired.exists(), result.stderr


@pytest.mark.parametrize("kind", ["outside", "repository", "worktrees", "sessions", "nested"])
def test_force_does_not_admit_unsupported_roots(workspace, invoke, snapshot, tmp_path, kind):
    repo, worktree, env = workspace
    candidates = {
        "outside": tmp_path / "outside",
        "repository": repo,
        "worktrees": worktree.parent,
        "sessions": Path(env["PLOT_SESSION_ROOT"]),
        "nested": worktree / ".claude",
    }
    target = candidates[kind]
    target.mkdir(exist_ok=True)
    before = snapshot(target)
    result = invoke(target, "--force")
    assert result.returncode != 0 and snapshot(target) == before


@pytest.mark.parametrize("kind", ["entry", "container"])
def test_unverified_orca_trash_layout_is_refused(workspace, invoke, snapshot, kind):
    _, worktree, _ = workspace
    target = worktree.parent / ".orca-worktree-trash/scratch"
    target.mkdir(parents=True)
    (target / "notes").write_text("unshipped work")
    if kind == "container":
        target = target.parent
    before = snapshot(target)
    result = invoke(target, "--force")
    assert result.returncode != 0 and snapshot(target) == before


@pytest.mark.parametrize("kind", ["main", "linked"])
def test_session_root_cannot_bypass_git_workspace_checks(workspace, invoke, snapshot, kind):
    """Bug: session-root routing deleted dirty or Git-locked workspaces without confirmation."""
    repo, worktree, env = workspace
    if kind == "main":
        env["PLOT_SESSION_ROOT"] = str(repo.parent)
        target = repo
    else:
        target = Path(env["PLOT_SESSION_ROOT"]) / "linked"
        target.parent.mkdir()
        git(repo, "worktree", "add", "-q", "-b", "linked", str(target))
        git(repo, "worktree", "lock", str(target))
    (target / "README.md").write_text("unsaved Git work\n")
    before = snapshot(target)
    result = invoke(target)
    assert result.returncode != 0 and snapshot(target) == before
    assert str(target) in git(repo, "worktree", "list")


def test_self_without_its_calling_worker_removes_nothing(workspace, invoke):
    """Bug: an outside caller ends a directory session, or --self deletes a forgotten tree."""
    _, worktree, env = workspace
    for target in (Path(env["PLOT_SESSION_ROOT"]) / "retired", worktree.parent / "forgotten"):
        target.mkdir(parents=True)
        result = invoke(target, "--self", "--force")
        assert result.returncode != 0 and target.is_dir()
    assert "registered worktree or a session directory" in result.stderr
