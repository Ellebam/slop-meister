"""Directory and repository sessions receive the same bounded capability set."""

import json
from pathlib import Path
import tomllib

import pytest

from tests.integration.install.installer_helpers import ROOT, environment, install


def test_directory_session_has_no_git_and_does_not_write_to_grants(tmp_path):
    env = environment(tmp_path)
    grant = tmp_path / "vault"
    grant.mkdir()
    workspace = tmp_path / "sessions/example-notes"
    install(env, "--directory", "example-notes", str(workspace), "--grant", str(grant))
    install(env, "--check", "example-notes", str(workspace), "--grant", str(grant))
    assert not (workspace / ".git").exists()
    for native in (".agents", ".claude"):
        for skill in ("vault-todos", "vault-optimize"):
            assert (workspace / native / "skills" / skill / "SKILL.md").is_file()
    assert not list(grant.iterdir())


def test_directory_snapshot_allows_claude_runtime_state_but_refuses_payload_drift(tmp_path):
    env = environment(tmp_path)
    workspace = tmp_path / "sessions/example-notes"
    install(env, "--directory", "example-notes", str(workspace))
    (workspace / ".claude/settings.local.json").write_text("{}\n")
    (workspace / ".claude/.cc-writes").mkdir()
    (workspace / ".claude/.cc-writes/record").write_text("{}\n")
    install(env, "--check", "example-notes", str(workspace))
    (workspace / ".claude/.cc-writes-extra").write_text("tampered\n")
    result = install(env, "--check", "example-notes", str(workspace), ok=False)
    assert "report the refusal to the operator" in result.stderr
    (workspace / ".claude/.cc-writes-extra").unlink()
    (workspace / "AGENTS.md").write_text("tampered\n")
    result = install(env, "--check", "example-notes", str(workspace), ok=False)
    assert "report the refusal to the operator" in result.stderr


@pytest.mark.parametrize(
    ("shape", "message"),
    [
        ("file", "Claude Code runtime path is not a directory"),
        ("root symlink", "symlinked configuration path"),
        ("nested symlink", "symlinked configuration path"),
    ],
)
def test_directory_snapshot_refuses_unsafe_claude_runtime_path(tmp_path, shape, message):
    env = environment(tmp_path)
    workspace = tmp_path / "sessions/example-notes"
    install(env, "--directory", "example-notes", str(workspace))
    writes = workspace / ".claude/.cc-writes"
    outside = tmp_path / "outside"
    outside.mkdir()
    if shape == "file":
        writes.write_text("{}\n")
    elif shape == "root symlink":
        writes.symlink_to(outside)
    else:
        writes.mkdir()
        (writes / "record").symlink_to(outside)
    result = install(env, "--check", "example-notes", str(workspace), ok=False)
    assert message in result.stderr


def test_both_tools_receive_only_validated_temporary_write_roots(tmp_path):
    env = environment(tmp_path)
    safe = tmp_path / "safe-tmp"
    safe.mkdir()
    env["TMPDIR"] = str(safe)
    workspace = tmp_path / "sessions/example-notes"
    install(env, "--directory", "example-notes", str(workspace))
    scratch = workspace / ".slopmeister-tmp"
    expected = {str(scratch)}
    access = json.loads((workspace / ".claude/access-settings.json").read_text())
    codex = tomllib.loads((workspace / ".codex/config.toml").read_text())
    review = f"{ROOT}/bin/slopmeister review review *"
    assert set(access["permissions"]["additionalDirectories"]) == expected
    assert set(codex["sandbox_workspace_write"]["writable_roots"]) == expected
    assert scratch.is_dir() and scratch.stat().st_mode & 0o777 == 0o700
    assert all(
        codex["sandbox_workspace_write"][key] is True
        for key in ("exclude_slash_tmp", "exclude_tmpdir_env_var")
    )

    assert "Edit(~/.local/state/slopmeister/**)" in access["permissions"]["deny"]
    replace = f"Bash({ROOT}/bin/slopmeister review replace *)"
    assert replace in access["permissions"]["allow"]
    edit_rules = {rule for rule in access["permissions"]["allow"] if rule.startswith("Edit(")}
    assert edit_rules == {"Edit(/" + path + "/**)" for path in {str(workspace), *expected}}
    assert "Bash" not in access["permissions"]["allow"]
    assert f"Bash({review})" in access["permissions"]["allow"]
    rules = (workspace / ".codex/rules/review.rules").read_text()
    assert f'"{ROOT}/bin/slopmeister", "review", "review"' in rules
    assert "replace" not in rules


def test_both_tools_allow_the_read_only_council(tmp_path):
    """Bug: a session must ask before each council round, or Codex lacks the rule Claude has."""
    workspace = tmp_path / "sessions/example-notes"
    install(environment(tmp_path), "--directory", "example-notes", str(workspace))
    access = json.loads((workspace / ".claude/access-settings.json").read_text())
    assert f"Bash({ROOT}/bin/slopmeister review council *)" in access["permissions"]["allow"]
    rules = (workspace / ".codex/rules/review-council.rules").read_text()
    assert f'"{ROOT}/bin/slopmeister", "review", "council"' in rules and '"allow"' in rules


def test_codex_grant_with_toml_syntax_stays_one_literal_root(tmp_path):
    """Bug: a grant path carrying quote, bracket, newline and table syntax escapes the
    writable_roots array and injects configuration into the Codex workspace config."""
    env = environment(tmp_path)
    grant = tmp_path / 'x"]\n[projects."a"]\ntrust_level = "trusted'
    grant.mkdir()
    workspace = tmp_path / "sessions/example-notes"
    install(env, "--directory", "example-notes", str(workspace), "--grant", str(grant))
    codex = tomllib.loads((workspace / ".codex/config.toml").read_text())
    assert "projects" not in codex
    assert str(grant.resolve()) in codex["sandbox_workspace_write"]["writable_roots"]


@pytest.mark.parametrize("shape", ("directory", "repository"))
def test_claude_runs_unsandboxed_and_only_the_named_path_vault_commit_skips_a_question(
    tmp_path, shape
):
    """A wider rule would run lint or any launcher subcommand without a question."""
    from tests.integration.install.installer_helpers import project, worktree

    env = environment(tmp_path)
    if shape == "directory":
        workspace = tmp_path / "sessions/example-notes"
        install(env, "--directory", "example-notes", str(workspace))
    else:
        workspace = worktree(project(tmp_path / "project"), "session")
        install(env, "--prepare", "example-app", str(workspace))
    access = json.loads((workspace / ".claude/access-settings.json").read_text())
    # Bug: an enabled block keeps failing gh pipes, ps and git's credential write, and an
    # omitted block lets a home sandbox setting silently re-enable it in every session.
    assert access["sandbox"] == {"enabled": False}
    # Bug: a second sandbox block in the project settings makes effective precedence unclear.
    assert "sandbox" not in json.loads((workspace / ".claude/settings.json").read_text())
    # Bug: with no sandbox the secret denies are the only guard on these commands.
    assert {"Bash(gh auth token)", "Bash(gh auth login)"} <= set(access["permissions"]["deny"])
    command = str(Path(env["HOME"]) / ".vault-git/bin/slopmeister-vault")
    assert "Bash(slopmeister-vault commit *)" not in access["permissions"]["allow"]
    for verb in ("commit", "adopt"):
        assert f"Bash({command} {verb} *)" in access["permissions"]["allow"]
        vault = (workspace / f".codex/rules/vault-{verb}.rules").read_text()
        assert json.dumps([command, verb]) in vault and 'decision="allow"' in vault
        for wider in ('["slopmeister-vault"]', "lint", "obsidian"):
            assert wider not in vault


def test_inherited_tmpdir_does_not_become_a_shared_grant(tmp_path):
    env = environment(tmp_path)
    env["TMPDIR"] = env["HOME"]
    workspace = tmp_path / "sessions/example-notes"
    install(env, "--directory", "example-notes", str(workspace))
    access = json.loads((workspace / ".claude/access-settings.json").read_text())
    assert access["permissions"]["additionalDirectories"] == [str(workspace / ".slopmeister-tmp")]


@pytest.mark.parametrize("problem", ["existing", "missing-grant", "inside-git"])
def test_directory_destination_and_grants_must_be_safe(tmp_path, problem):
    env = environment(tmp_path)
    workspace = tmp_path / "sessions/worker"
    args = ["--directory", "example-notes", str(workspace)]
    if problem == "existing":
        workspace.mkdir(parents=True)
    elif problem == "missing-grant":
        args += ["--grant", str(tmp_path / "missing")]
    else:
        from tests.support.repos import scratch_repo

        repo = scratch_repo(tmp_path / "repo")
        workspace = repo / "session"
        args = ["--directory", "example-notes", str(workspace)]
    result = install(env, *args, ok=False)
    assert "config-install:" in result.stderr
    if problem == "inside-git":
        assert "session directory must be outside every Git repository" in result.stderr
        assert not workspace.exists()


def test_allocation_is_ignored_and_saved_with_delivery_state(tmp_path):
    from tests.integration.install.installer_helpers import project, worktree
    from tests.support.repos import git

    env = environment(tmp_path)
    repo = project(tmp_path / "project")
    workspace = worktree(repo, "allocated")
    install(env, "--prepare", "example-app", str(workspace), ".slot.env")
    (workspace / ".slot.env").write_text("APP_PORT=4100\n")
    install(env, "--check", "example-app", str(workspace))
    assert git(workspace, "check-ignore", ".slot.env").strip() == ".slot.env"
    gitdir = Path(git(workspace, "rev-parse", "--absolute-git-dir").strip())
    assert (
        json.loads((gitdir / "slopmeister-config/state.json").read_text())["allocation"]
        == ".slot.env"
    )
