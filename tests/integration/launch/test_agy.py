"""An agy worker starts with Slopmeister's rules, deny rules and the exact kickoff, and the
launcher refuses what agy cannot do yet before it prepares anything."""

import json
import os
from pathlib import Path
import shlex
import signal
import subprocess
import sys

import pytest

from slopmeister.agy import launch as agy
from slopmeister.agy.rules import GUARD, HOOK
from slopmeister.launch import closure
from slopmeister.launch.model import INBOX_NOTICE, Launch, Stop
from slopmeister.workstation import rules
from tests.integration.launch.helpers import (
    ROOT,
    executable,
    launch,
    launch_in_process,
    live_tool,
    machine,
    reported,
    target,
)
from tests.support.repos import git

RECORDER = (
    "#!/usr/bin/env python3\nimport json, os, sys\n"
    "keys = ('SLOPMEISTER_SESSION_WORKSPACE', 'TMPDIR', 'SLOPMEISTER_SECRET_BROKER',\n"
    "        'SLOPMEISTER_AGY_DENY')\n"
    "record = {'argv': sys.argv[1:], 'env': {k: os.environ.get(k) for k in keys}}\n"
    "open(os.environ['MODEL_ARGS'], 'w').write(json.dumps(record))\n"
)
CLIENT, AGY = "example-client", "example-client-agy"
PLOT = (
    '[plot]\nbase = "code"\n[target]\ntasks = "manual"\nunattended = true\n'
    '[target.repository]\ncommit = "allow"\nshipping = "allow"\n[slots]\nnone = true\n'
)


def install_guard(home: Path) -> None:
    """The hook as task home:install writes it, with the installed program running this
    checkout's guard."""
    hooks = home / ".gemini/config/hooks.json"
    hooks.parent.mkdir(parents=True, exist_ok=True)
    hooks.write_text(json.dumps({HOOK: GUARD}))
    python = f"{shlex.quote(sys.executable)} -P -m slopmeister.session.agy_guard"
    program = f"#!/bin/sh\nPYTHONPATH={shlex.quote(str(ROOT))} exec {python}\n"
    executable(home / ".local/bin/slopmeister-prompt", program)
    rules.install(home, home / "backups", rules.AGY_LIVE)


def world_with_agy(tmp_path: Path, plot: str = PLOT):
    world = machine(tmp_path)
    (tmp_path / f"plots/{CLIENT}/plot.toml").write_text(plot)
    executable(tmp_path / "bin/agy", RECORDER)
    install_guard(tmp_path / "home")
    return world, target(tmp_path / "repo")


def started(world, tmp_path: Path, *args: str) -> dict:
    """Run the launcher's command file with the stand-in agy and return what agy received."""
    return started_from(world, tmp_path, launch(world, *args))


def started_from(world, tmp_path: Path, result) -> dict:
    command = reported(result.stdout, "command file")
    record = tmp_path / "argv.json"
    subprocess.run(["zsh", "-f", command], env={**world.env, "MODEL_ARGS": str(record)}, check=True)
    return json.loads(record.read_text())


def test_command_file_starts_agy_with_owned_rules(tmp_path):
    """Bug: agy asks for folder trust, runs commands in its sandbox where op fails, adds the
    vault as a rules folder, sends feedback surveys, or gets a kickoff zsh mangled."""
    world, repo = world_with_agy(tmp_path)
    kickoff = 'Mode: freeform\n\nIt\'s "quoted" $(touch SHOULD-NOT-EXIST) `false` $HOME'
    args = ("--tool", "agy", "--model", "gemini-4-neon-high")
    result = launch(world, str(repo), CLIENT, AGY, *args, kickoff=kickoff)
    record = tmp_path / "argv.json"
    command = reported(result.stdout, "command file")
    subprocess.run(["zsh", "-f", command], env={**world.env, "MODEL_ARGS": str(record)}, check=True)
    recorded = json.loads(record.read_text())
    worktree = repo / ".worktrees" / AGY
    argv = recorded["argv"]
    assert argv[0] == "--settings"
    assert argv[2:] == ["--model", "gemini-4-neon-high", "-i", kickoff + INBOX_NOTICE]
    assert not list(tmp_path.rglob("SHOULD-NOT-EXIST"))
    assert "--add-dir" not in Path(command).read_text()
    assert recorded["env"] == {
        "SLOPMEISTER_SESSION_WORKSPACE": str(worktree),
        "TMPDIR": str(worktree / ".slopmeister-tmp"),
        "SLOPMEISTER_SECRET_BROKER": "1",
        "SLOPMEISTER_AGY_DENY": "[]",
    }
    settings = json.loads(argv[1])
    assert settings["trustedWorkspaces"] == [os.path.realpath(worktree)]
    assert settings["toolPermission"] == "always-proceed"
    assert settings["enableTerminalSandbox"] is False
    assert (settings["showFeedbackSurvey"], settings["useG1Credits"]) == (False, False)
    vault = os.path.realpath(world.vault)
    assert {f"read_file({vault})", f"write_file({vault})"} <= set(settings["permissions"]["allow"])
    assert "command(op read)" in settings["permissions"]["deny"]
    assert f"write_file({worktree / '.claude/skills/deliver'})" in settings["permissions"]["deny"]


def test_extra_tool_arguments_are_refused(tmp_path):
    """Bug: `-- --add-dir` or `-- --settings` weakens the rules or loads foreign rules."""
    world, repo = world_with_agy(tmp_path)
    for extra in (["--add-dir", "/"], ["--settings", "{}"], ["--conversation", "x"]):
        result = launch(world, str(repo), CLIENT, AGY, "--tool", "agy", "--", *extra, ok=False)
        assert "would override Slopmeister-owned configuration: " + extra[0] in result.stderr
        assert "see docs/agy.md" in result.stderr


def test_redispatch_of_an_agy_worker_keeps_its_tool_and_saved_model(tmp_path):
    """Bug: a redispatch without --tool read the agy worker as a Claude worker and closed it,
    and an agy redispatch dropped the saved model, so the replacement ran on agy's default."""
    world, repo = world_with_agy(tmp_path)
    launch(world, str(repo), CLIENT, AGY, "--tool", "agy", "--model", "gemini-4-neon-high")
    launch(world, str(repo), CLIENT, f"{CLIENT}-claude")
    for name, args, message in (
        (AGY, (), "the saved worker runs agy, so its recovery needs --tool agy"),
        (f"{CLIENT}-claude", ("--tool", "agy"), "runs claude, so its recovery needs --tool claude"),
    ):
        refused = launch(world, str(repo), CLIENT, name, "--redispatch", *args, ok=False)
        assert message in refused.stderr
    again = launch(world, str(repo), CLIENT, AGY, "--redispatch", "--tool", "agy")
    tokens = shlex.split(Path(reported(again.stdout, "command file")).read_text().splitlines()[-1])
    assert tokens[tokens.index("-i") - 2 : tokens.index("-i")] == ["--model", "gemini-4-neon-high"]


@pytest.mark.xdist_group("launch-processes")
def test_agy_redispatch_closure_stops_the_one_agy_worker_and_refuses_two(tmp_path, monkeypatch):
    """Bug: agy had no recovery, so a worker past the compaction limit could not be replaced.
    Closure finds the agy predecessor by its folder, because agy carries no session name."""
    world, repo = world_with_agy(tmp_path)
    launch(world, str(repo), CLIENT, AGY, "--tool", "agy")
    worktree = repo / ".worktrees" / AGY
    monkeypatch.setenv("PLOT_SESSION_STATE_DIR", world.env["PLOT_SESSION_STATE_DIR"])
    monkeypatch.setenv("CODEX_HOME", str(tmp_path / "codex"))
    monkeypatch.setattr(closure.time, "sleep", lambda seconds: None)
    request = Launch(CLIENT, AGY, str(repo), tool="agy", claude_wt=worktree)
    workers = [live_tool(tmp_path, worktree, "agy") for _ in range(2)]
    try:
        with pytest.raises(Stop, match="multiple agents occupy"):
            closure.close(request)
        assert all(worker.poll() is None for worker in workers)
        workers[1].kill()
        workers[1].wait()
        closure.close(request)
        # Closure stops children first, so the Linux script can exit with its sleep's signal.
        assert workers[0].wait(timeout=5) in (-signal.SIGTERM, 128 + signal.SIGTERM)
    finally:
        for worker in workers:
            if worker.poll() is None:
                worker.kill()
                worker.wait()


@pytest.mark.xdist_group("launch-processes")
def test_agy_redispatch_refuses_a_workspace_another_tool_occupies(tmp_path):
    """Bug: closure stops the workspace's one occupant, so an agy redispatch after the agy
    worker stopped would close a Claude session open in the same folder."""
    world, repo = world_with_agy(tmp_path)
    launch(world, str(repo), CLIENT, AGY, "--tool", "agy")
    (tmp_path / "bin/pgrep").unlink()  # the real process table
    other = live_tool(tmp_path, repo / ".worktrees" / AGY, "claude")
    try:
        args = (CLIENT, AGY, "--redispatch", "--tool", "agy")
        refused = launch(world, str(repo), *args, ok=False)
        assert "a claude process occupies the agy worker's workspace" in refused.stderr
        assert other.poll() is None
    finally:
        os.killpg(other.pid, signal.SIGKILL)
        other.wait()


@pytest.mark.xdist_group("launch-processes")
def test_abandon_closes_a_running_agy_worker(tmp_path):
    """Bug: --abandon refused a running agy worker, so a stuck worker kept its claim until the
    operator closed its tab by hand."""
    world, repo = world_with_agy(tmp_path)
    launch(world, str(repo), CLIENT, AGY, "--tool", "agy")
    worktree = repo / ".worktrees" / AGY
    handoff = worktree / "handoff.md"
    handoff.write_text("Stopped.\n")
    (tmp_path / "bin/pgrep").unlink()  # the real process table
    live = live_tool(tmp_path, worktree, "agy")
    try:
        abandon = (CLIENT, AGY, "--tool", "agy", "--abandon", "--handoff", str(handoff))
        released = launch(world, str(repo), *abandon)
        assert "predecessor closed" in released.stdout
        assert live.wait(timeout=5) in (-signal.SIGTERM, 128 + signal.SIGTERM)
    finally:
        if live.poll() is None:
            os.killpg(live.pid, signal.SIGKILL)
            live.wait()


@pytest.mark.xdist_group("launch-processes")
@pytest.mark.parametrize(("tool", "other_tool"), [("agy", "claude"), ("claude", "agy")])
def test_agy_closure_keeps_another_tools_process_that_appears_after_preflight(
    tmp_path, monkeypatch, tool, other_tool
):
    """Bug: the preflight saw only the worker, then another tool's session opened in the folder,
    and the closure stopped that session as the workspace's one occupant. A Claude recovery
    passes the preflight without a census, so the closure is its only check."""
    world, repo = world_with_agy(tmp_path)
    launch(world, str(repo), CLIENT, AGY, "--tool", "agy")
    worktree = repo / ".worktrees" / AGY
    monkeypatch.setenv("PLOT_SESSION_STATE_DIR", world.env["PLOT_SESSION_STATE_DIR"])
    monkeypatch.setenv("CODEX_HOME", str(tmp_path / "codex"))
    other = live_tool(tmp_path, worktree, other_tool)
    try:
        with pytest.raises(Stop, match=f"a {other_tool} process occupies the {tool} workspace"):
            closure.close(Launch(CLIENT, AGY, str(repo), tool=tool, claude_wt=worktree))
        assert other.poll() is None
    finally:
        os.killpg(other.pid, signal.SIGKILL)
        other.wait()


@pytest.mark.parametrize("name", ["GEMINI.md", ".agent", "_agents"])
def test_foreign_agy_configuration_refuses_before_preparation(tmp_path, name):
    """Bug: agy loads the repository's own rules or skills beside the Slopmeister agreement."""
    world, repo = world_with_agy(tmp_path)
    (repo / name).mkdir() if name.startswith((".", "_")) else (repo / name).write_text("x")
    result = launch(world, str(repo), CLIENT, AGY, "--tool", "agy", ok=False)
    assert f"agy would also load {name}" in result.stderr
    assert not (repo / ".worktrees").exists()


@pytest.mark.parametrize("committed", [True, False], ids=["head", "staged"])
def test_foreign_configuration_in_git_refuses_before_preparation(tmp_path, committed):
    """Bug: GEMINI.md missing on disk reaches the worktree from HEAD or from the index."""
    world, repo = world_with_agy(tmp_path)
    (repo / "GEMINI.md").write_text("x")
    git(repo, "add", "GEMINI.md")
    if committed:
        git(repo, "commit", "-q", "-m", "rules")
        git(repo, "rm", "-q", "--cached", "GEMINI.md")
    (repo / "GEMINI.md").unlink()
    result = launch(world, str(repo), CLIENT, AGY, "--tool", "agy", ok=False)
    assert "agy would also load GEMINI.md" in result.stderr
    assert not (repo / ".worktrees").exists()


def test_foreign_configuration_refuses_before_the_issue_claim(tmp_path):
    """Bug: the agy refusal came after the issue claim took its lock and read the tracker."""
    world, repo = world_with_agy(tmp_path, PLOT.replace('tasks = "manual"', 'tasks = "github"'))
    executable(tmp_path / "bin/gh", f"#!/bin/sh\ntouch {tmp_path / 'fetched'}\n")
    (repo / "GEMINI.md").write_text("x")
    result = launch(world, str(repo), CLIENT, AGY, "--tool", "agy", "--issue", "7", ok=False)
    assert "agy would also load GEMINI.md" in result.stderr
    assert not (tmp_path / "fetched").exists()
    assert not world.state.exists()
    assert not (repo / ".worktrees").exists()


@pytest.mark.parametrize("settings", ['{"useG1Credits": true}', "{"])
def test_user_level_credits_refuse_before_preparation(tmp_path, settings):
    """Bug: agy inherits a user-level useG1Credits true over the launch's false and spends paid
    AI credits, or the launcher starts while it cannot read that setting."""
    world, repo = world_with_agy(tmp_path)
    user = tmp_path / "home/.gemini/antigravity-cli/settings.json"
    user.write_text(settings)
    result = launch(world, str(repo), CLIENT, AGY, "--tool", "agy", ok=False)
    assert "useG1Credits" in result.stderr and "docs/agy.md" in result.stderr
    assert not (repo / ".worktrees").exists()
    user.unlink()
    rules.install(tmp_path / "home", tmp_path / "backups", rules.AGY_LIVE)
    assert not launch(world, str(repo), CLIENT, AGY, "--tool", "agy").stderr.count("useG1")


def test_service_action_plot_without_profile_refuses_before_preparation(tmp_path, monkeypatch):
    monkeypatch.setattr("slopmeister.install.prepare.admit", lambda: None)
    world, repo = world_with_agy(
        tmp_path,
        PLOT.replace('tasks = "manual"', 'tasks = "manual"\nservice_actions = ["asc-read"]'),
    )
    result = launch_in_process(world, str(repo), CLIENT, AGY, "--tool", "agy", ok=False)
    assert "action profile is missing or unreadable" in result.stderr
    assert not (repo / ".worktrees").exists()


def test_agreement_estimate_equals_the_installed_rules(tmp_path, monkeypatch):
    """Bug: the size refusal checks a smaller text than the AGENTS.md agy reads."""
    world, repo = world_with_agy(tmp_path, PLOT + '[hypergrowth]\nacceptance = "operator"\n')
    launch(world, str(repo), CLIENT, AGY, "--tool", "agy")
    installed = (repo / ".worktrees" / AGY / "AGENTS.md").read_bytes()
    for name in ("PLOT_DECLARATIONS", "HOME"):
        monkeypatch.setenv(name, world.env[name])
    assert agy._agreement_size(Launch(CLIENT, AGY, str(repo), tool="agy")) == len(installed)


def test_a_plot_that_asks_first_refuses_agy_before_preparation(tmp_path):
    """Bug: agy has no approval menu, so in an ask-first plot every guarded command would run
    without the question Claude and Codex show."""
    world, repo = world_with_agy(tmp_path, PLOT.replace("unattended = true\n", ""))
    result = launch(world, str(repo), CLIENT, AGY, "--tool", "agy", ok=False)
    assert "does not set target.unattended = true" in result.stderr
    assert not (repo / ".worktrees").exists()


def test_missing_binary_refuses(tmp_path):
    world, repo = world_with_agy(tmp_path)
    (tmp_path / "bin/agy").unlink()
    (tmp_path / "python").mkdir()
    (tmp_path / "python/python3").symlink_to(sys.executable)
    kept = [
        entry for entry in world.env["PATH"].split(os.pathsep) if not (Path(entry) / "agy").exists()
    ]
    path = os.pathsep.join([str(tmp_path / "python"), *kept])
    result = launch(world, str(repo), CLIENT, AGY, "--tool", "agy", ok=False, PATH=path)
    assert "agy not found on PATH" in result.stderr


@pytest.mark.parametrize(
    ("option", "message"),
    [
        (("--weekly-update",), "weekly sessions need Claude, not agy"),
        (("--proof-for", "owner-1"), "a proof session needs Claude or Codex native approval"),
    ],
    ids=["weekly", "proof"],
)
def test_unsupported_session_roles_refuse_before_preparation(tmp_path, option, message):
    """Bug: an agy worker becomes a weekly or proof session it cannot run."""
    world, repo = world_with_agy(tmp_path)
    result = launch(world, str(repo), CLIENT, AGY, "--tool", "agy", *option, ok=False)
    assert message in result.stderr
    assert not (repo / ".worktrees").exists()


def test_directory_session_starts_agy_with_the_vault_granted(tmp_path):
    """Bug: an agy directory session cannot reach the vault, or runs outside its rules."""
    world, _ = world_with_agy(tmp_path)
    result = launch(world, CLIENT, AGY, "--directory", "--tool", "agy")
    record = tmp_path / "argv.json"
    command = reported(result.stdout, "command file")
    subprocess.run(["zsh", "-f", command], env={**world.env, "MODEL_ARGS": str(record)}, check=True)
    session = world.sessions / AGY
    settings = json.loads(json.loads(record.read_text())["argv"][1])
    assert settings["trustedWorkspaces"] == [os.path.realpath(session)]
    vault = os.path.realpath(world.vault)
    assert {f"read_file({vault})", f"write_file({vault})"} <= set(settings["permissions"]["allow"])
    assert f"write_file({session / '.agents/skills/deliver'})" in settings["permissions"]["deny"]
    assert (
        (session / "AGENTS.md")
        .read_text()
        .startswith((ROOT / f"dist/codex/plots/{CLIENT}.md").read_text().rstrip("\n"))
    )
