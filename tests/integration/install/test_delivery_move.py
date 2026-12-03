"""The private exclusion stays local while saved workspace identity remains fixed."""

from pathlib import Path

from tests.integration.install.installer_helpers import install, prepared
from tests.support.repos import git


def test_moved_checkout_keeps_relative_delivery_exclusion(tmp_path):
    """Bug: moving a checkout exposes injected files because its exclusion path was absolute."""
    installed = prepared(tmp_path)
    exclude = git(installed.workspace, "config", "--worktree", "core.excludesFile").strip()
    assert not Path(exclude).is_absolute()

    moved = tmp_path / "moved"
    installed.repo.rename(moved)
    workspace = moved / ".worktrees" / installed.workspace.name
    git(moved, "worktree", "repair", str(workspace))

    assert not git(workspace, "status", "--porcelain", "--untracked-files=all")
    result = install(installed.env, "--check", "example-app", str(workspace), ok=False)
    assert f"this workspace moved from {installed.workspace} to {workspace}" in result.stderr


def test_version_two_state_refuses_redispatch_with_generic_identity_message(tmp_path):
    """Bug: redispatch gives obsolete Git guard recovery advice for an unsupported state."""
    installed = prepared(tmp_path)
    gitdir = Path(git(installed.workspace, "rev-parse", "--absolute-git-dir").strip())
    state = gitdir / "slopmeister-config/state.json"
    state.write_text(state.read_text().replace('"version": 3', '"version": 2'))

    result = install(installed.env, "--check", "example-app", str(installed.workspace), ok=False)

    assert "saved configuration identity or permission disagrees with this launch" in result.stderr
    assert "core.hooksPath" not in result.stderr
