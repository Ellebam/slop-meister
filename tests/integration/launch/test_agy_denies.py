"""In a plot that denies commit or shipping, an agy worker starts with the plot's Git denies, and
its guard refuses them."""

import json
import os
from pathlib import Path
import subprocess
import sys

import pytest

from slopmeister.agy import launch as agy
from tests.integration.launch.helpers import ROOT, executable, launch
from tests.integration.launch.test_agy import PLOT, started, started_from, world_with_agy


def guard(line: str, recorded: dict, home: Path) -> dict:
    """The installed hook's module, with the environment agy passes to its hooks and a global
    deny list without Git rules."""
    settings = home / ".gemini/antigravity-cli/settings.json"
    settings.parent.mkdir(parents=True, exist_ok=True)
    settings.write_text('{"permissions": {"deny": []}}')
    event = json.dumps({"toolCall": {"name": "run_command", "args": {"CommandLine": line}}})
    env = {"HOME": str(home), "PYTHONPATH": str(ROOT), "PATH": os.environ["PATH"]}
    if recorded["env"]["SLOPMEISTER_AGY_DENY"] is not None:
        env["SLOPMEISTER_AGY_DENY"] = recorded["env"]["SLOPMEISTER_AGY_DENY"]
    done = subprocess.run(
        [sys.executable, "-P", "-m", "slopmeister.session.agy_guard"],
        input=event, env=env, capture_output=True, text=True, check=True, cwd=home,
    )  # fmt: skip
    return json.loads(done.stdout)


@pytest.mark.parametrize(
    ("change", "denied", "allowed"),
    [
        (("commit", 'commit = "deny"'), ["git commit -m x", "git push"], ["git status"]),
        (("shipping", 'shipping = "deny"'), ["git push origin x"], ["git commit -m x"]),
        (("shipping", ""), ["git push origin x"], ["git commit -m x"]),
    ],
    ids=["denied-commit", "denied-shipping", "omitted-shipping"],
)
@pytest.mark.parametrize("directory", [False, True])
def test_denied_plot_permission_starts_agy_with_its_git_denies(
    tmp_path, change, denied, allowed, directory
):
    """Bug: a plot that denies commit or shipping refused agy, so such a plot had no agy worker.
    agy has no approval menu, so the guard refuses what Claude and Codex ask for. A directory
    session has no repository and no Git rules, as for Claude and Codex."""
    permission, replacement = change
    world, repo = world_with_agy(tmp_path, PLOT.replace(f'{permission} = "allow"', replacement))
    args = (
        ("example-client", "example-client-agy", "--directory")
        if directory
        else (str(repo), "example-client", "example-client-agy")
    )
    recorded = started(world, tmp_path, *args, "--tool", "agy")
    home = tmp_path / "agy-home"
    inline = json.loads(recorded["argv"][1])["permissions"]["deny"]
    session = json.loads(recorded["env"]["SLOPMEISTER_AGY_DENY"])
    assert set(session) <= set(inline)
    if directory:
        assert session == []
        denied, allowed = [], denied + allowed
    else:
        worktree = repo / ".worktrees/example-client-agy"
        helper = "python3 *.claude/skills/deliver/scripts/deliver.py"
        rules = {"command(git -C * push)", "command(git -C * push *)", f"command({helper} *)"}
        assert rules <= set(session)
        script = ".claude/skills/deliver/scripts/deliver.py"
        denied = [
            *denied,
            f"git -C {worktree} push",
            "git -C . push origin x",
            f"cd /x && python3 {worktree / script} push-only",
            f"python3 {script} push-only",
        ]
    for line in denied:
        assert guard(line, recorded, home)["decision"] == "deny", line
    for line in allowed:
        assert guard(line, recorded, home) == {"decision": "allow"}, line


@pytest.mark.parametrize(
    ("stale", "answer"),
    [
        ("no-hook", ""),
        ("ignores-session-denies", '{"decision": "allow"}'),
        ("global-rule-names-probe", f'{{"decision": "deny", "reason": "command({agy.PROBE})"}}'),
    ],
)
def test_stale_guard_refuses_a_denied_plot_before_preparation(tmp_path, stale, answer):
    """Bug: a guard installed before session denies existed lets every Git deny through, also
    when a global rule happens to deny the probe."""
    world, repo = world_with_agy(tmp_path, PLOT.replace('shipping = "allow"', 'shipping = "deny"'))
    home = tmp_path / "home"
    if stale == "no-hook":
        (home / ".gemini/config/hooks.json").unlink()
    else:
        executable(home / ".local/bin/slopmeister-prompt", f"#!/bin/sh\necho '{answer}'\n")
    result = launch(
        world, str(repo), "example-client", "example-client-agy", "--tool", "agy", ok=False
    )
    assert "run task home:install" in result.stderr
    assert not (repo / ".worktrees").exists()


def test_missing_guard_refuses_a_plot_without_git_denies(tmp_path):
    """Bug: a plot that allows commit and shipping started agy without its guard, so nothing
    refused the global deny list."""
    world, repo = world_with_agy(tmp_path)
    (tmp_path / "home/.gemini/config/hooks.json").unlink()
    result = launch(
        world, str(repo), "example-client", "example-client-agy", "--tool", "agy", ok=False
    )
    assert "run task home:install" in result.stderr
    assert not (repo / ".worktrees").exists()


@pytest.mark.parametrize("directory", [False, True])
@pytest.mark.parametrize("policy", ['{"permissions": {"deny": []}}', None])
def test_stale_global_policy_refuses_before_preparation(tmp_path, directory, policy):
    """Bug: a current guard with stale or missing agy settings passed the probe, so the guard
    allowed a command the global deny list denies."""
    world, repo = world_with_agy(tmp_path)
    settings = tmp_path / "home/.gemini/antigravity-cli/settings.json"
    if policy is None:
        settings.unlink()
    else:
        settings.write_text(policy)
    if directory:
        notes = tmp_path / "plots/example-notes/plot.toml"
        notes.write_text(notes.read_text().replace("[target]\n", "[target]\nunattended = true\n"))
        args = ("example-notes", "example-notes-agy", "--directory")
    else:
        args = (str(repo), "example-client", "example-client-agy")
    result = launch(world, *args, "--tool", "agy", ok=False)
    assert "antigravity-cli/settings.json" in result.stderr
    assert "run task home:install" in result.stderr
    assert not (repo / ".worktrees").exists()
    assert not (world.sessions / "example-notes-agy").exists()


@pytest.mark.parametrize(
    ("options", "notice"),
    [(("--kind", "routine"), True), (("--tier", "default", "needs judgment"), False)],
)
def test_directory_plot_session_starts_agy(tmp_path, options, notice):
    """Bug: a directory plot had no agy worker, or its tier options were refused."""
    world, _ = world_with_agy(tmp_path)
    notes = tmp_path / "plots/example-notes/plot.toml"
    notes.write_text(notes.read_text().replace("[target]\n", "[target]\nunattended = true\n"))
    result = launch(
        world, "example-notes", "example-notes-agy", "--directory", "--tool", "agy", *options
    )
    recorded = started_from(world, tmp_path, result)
    assert recorded["env"]["SLOPMEISTER_AGY_DENY"] == "[]"
    assert ("agy has no light model" in result.stdout) is notice
