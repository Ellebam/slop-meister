"""Prepared worktrees are isolated snapshots with preserved repository state."""

import json
from pathlib import Path
import tomllib

import pytest

from slopmeister.install import snapshot
from slopmeister.install.entries import entry_text
from slopmeister.session import secret_approval, secret_run
from tests.integration.install.installer_helpers import (
    ROOT,
    environment,
    install,
    state,
    worktree,
)
from tests.support.repos import git, scratch_repo


def test_preparation_replaces_only_root_configuration(installed):
    workspace = installed.workspace
    home = json.loads((ROOT / "dist/claude/settings.json").read_text())["permissions"]
    access = json.loads((workspace / ".claude/access-settings.json").read_text())
    assert access["permissions"]["deny"] == [
        *home["deny"],
        "Edit(~/.local/state/slopmeister/**)",
        *(
            "Edit(/" + str(workspace / native / "skills" / skill) + "/**)"
            for native in (".agents", ".claude")
            for skill in ("ci-rerun", "deliver")
        ),
    ]
    assert not (workspace / "CLAUDE.md").is_symlink()
    assert git(workspace, "show", ":AGENTS.md").strip() == "original agreement"
    assert not (workspace / ".claude/skills/neighbour").exists()
    assert not (workspace / ".claude/settings.local.json").exists()
    assert not (workspace / "product/.claude").exists()
    assert not (workspace / "product/.codex").exists()


def test_op_refuses_every_contract_deny_prefix_in_a_prepared_workspace(installed, monkeypatch):
    """Bug: a moved rules file or a new rule form lets a denied command run behind `op run`."""
    monkeypatch.setenv(secret_approval.WORKSPACE, str(installed.workspace))
    contract = tomllib.loads((ROOT / "src/permissions.toml").read_text())["command"]
    denies = [entry for entry in contract if entry["decision"] == "deny"]
    prefixes = [p for e in denies for p in (e["prefixes"] if "prefixes" in e else [e["prefix"]])]
    assert prefixes
    for prefix in prefixes:
        words = prefix.split()
        # The two delivered patterns refuse the bare prefix and the prefix with more words.
        for command in (words, [*words, "more"]):
            with pytest.raises(ValueError, match="is denied in this session"):
                secret_run.guard(command, "run")
        secret_run.guard([*words[:-1], words[-1] + "more"], "run")
    for blocked in (
        ["defaults", "write", "/sim/.GlobalPreferences", "AppleLanguages", "-array", "de"],
        ["defaults", "delete", "/sim/.GlobalPreferences.plist", "AppleLanguages"],
        ["/usr/bin/defaults", "write", "-g", "AppleLanguages", "-array", "de"],
        ["sh", "-c", "defaults write -g AppleLanguages -array de"],
    ):
        with pytest.raises(ValueError, match="xcrun simctl spawn <udid> defaults write -g"):
            secret_run.guard(blocked, "run")
    for allowed in (
        ["xcrun", "simctl", "spawn", "1234", "defaults", "write", "-g", "AppleLanguages"],
        ["defaults", "read", "-g", "AppleLanguages"],
    ):
        secret_run.guard(allowed, "run")


def test_prepared_worktree_is_clean_and_repository_isolated(installed):
    repo, workspace = installed.repo, installed.workspace
    sibling = worktree(repo, "sibling")
    assert not git(workspace, "status", "--short", "--untracked-files=all")
    assert git(repo, "config", "core.hooksPath").strip() == ".hooks"
    assert git(sibling, "config", "core.hooksPath").strip() == ".hooks"
    assert (sibling / "AGENTS.md").read_text() == "original agreement\n"
    assert (workspace / "product/AGENTS.md").read_text() == "product document\n"
    assert git(repo, "rev-parse", "HEAD").strip() == installed.baseline


def test_delivered_helpers_are_copies_and_snapshot_drift_is_refused(installed):
    workspace = installed.workspace
    for native in (".agents", ".claude"):
        helper = workspace / native / "skills/deliver/scripts/deliver.py"
        bound = state(workspace)[0].parent / snapshot.DIRECTORY
        assert helper.read_text() == entry_text("slopmeister.session.ship", bound)
        assert not helper.is_symlink()
        original = helper.read_bytes()
        assert helper.stat().st_mode & 0o777 == 0o444
        helper.chmod(0o644)
        helper.write_bytes(original + b"\nchanged helper\n")
        result = install(installed.env, "--check", "example-app", str(workspace), ok=False)
        assert "saved session configuration" in result.stderr
        helper.write_bytes(original)
        helper.chmod(0o444)
    install(installed.env, "--check", "example-app", str(workspace))


def test_existing_permission_and_payload_ignore_later_source_changes(installed, tmp_path):
    path, saved = state(installed.workspace)
    assert saved["shipping"] == "allow"
    before = installed.workspace.joinpath("AGENTS.md").read_bytes()
    target = Path(installed.env["PLOT_DECLARATIONS"]) / "example-app/plot.toml"
    target.write_text(target.read_text().replace('shipping = "allow"', 'shipping = "deny"'))
    install(installed.env, "--check", "example-app", str(installed.workspace))
    assert installed.workspace.joinpath("AGENTS.md").read_bytes() == before
    assert path.exists()


def test_tracked_config_symlink_is_replaced_not_followed(tmp_path):
    """Bug: preparation writes the session configuration through a tracked `.claude` link into
    a directory outside the repository, or leaves the link in place."""
    outside = tmp_path / "outside"
    outside.mkdir()
    (outside / "ordinary").write_text("keep\n")
    repo = scratch_repo(tmp_path / "project")
    (repo / ".claude").symlink_to(outside)
    git(repo, "add", ".claude")
    git(repo, "commit", "-q", "-m", "Link configuration")
    workspace = worktree(repo, "worker")
    install(environment(tmp_path), "--prepare", "example-app", str(workspace))
    assert not (workspace / ".claude").is_symlink()
    assert (workspace / ".claude/access-settings.json").is_file()
    assert [path.name for path in outside.iterdir()] == ["ordinary"]
    assert (outside / "ordinary").read_text() == "keep\n"
    assert not git(repo, "status", "--porcelain")
