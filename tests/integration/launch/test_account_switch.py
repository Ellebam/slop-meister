"""A worker start and a redispatch run on the Claude account selected in Orca at that moment."""

import io
import json
import os
from pathlib import Path
import sys

import pytest

from slopmeister import paths
from slopmeister.launch import cli
from tests.integration.launch.helpers import KICKOFF, Machine, launch, machine, target
from tests.support.repos import git


@pytest.fixture
def world(tmp_path) -> Machine:
    """A shell outside Orca, like a bot's, with two account homes and no selection yet."""
    world = machine(tmp_path)
    for name in ("CLAUDE_CONFIG_DIR", "ORCA_CLAUDE_PROFILE_POINTER"):
        world.env.pop(name, None)
    for name in ("first", "second"):
        (tmp_path / "accounts" / name / "home").mkdir(parents=True)
    _selection(world).parent.mkdir(parents=True)
    return world


def _selection(world: Machine) -> Path:
    """Where Orca writes the selection on this host, read with no Orca variable set."""
    return paths.claude_selection(Path(world.env["HOME"]), world.env)


def _select(world: Machine, name: str) -> Path:
    home = world.root / "accounts" / name / "home"
    _selection(world).write_text(f"{home}\n")
    return home


def _trusted(store: Path, repo: Path) -> bool:
    if not store.is_file():
        return False
    project = json.loads(store.read_text())["projects"].get(str(repo), {})
    return project.get("hasTrustDialogAccepted") is True


def test_launch_and_redispatch_follow_the_selection_of_the_moment(world, tmp_path):
    """Bug: a worker starts on the system login, or a redispatch keeps the account it had."""
    repo = target(tmp_path / "repo")
    git(repo, "remote", "add", "origin", "https://example.invalid/fixture/scratch.git")
    args = [str(repo), "example-client", "example-client-one", "--tool", "claude"]
    first = _select(world, "first")
    started = launch(world, *args)
    marked = "env CLAUDE_CONFIG_DIR='{0}' ORCA_CLAUDE_INJECTED_CONFIG_DIR='{0}'"
    assert marked.format(first) in started.stdout
    assert _trusted(first / ".claude.json", repo)

    second = _select(world, "second")
    moved = launch(world, *args, "--redispatch")
    assert marked.format(second) in moved.stdout
    assert _trusted(second / ".claude.json", repo)

    _selection(world).write_text("")
    # The redispatching session itself still runs on the account Orca gave it.
    stale = {"CLAUDE_CONFIG_DIR": str(second), "ORCA_CLAUDE_INJECTED_CONFIG_DIR": str(second)}
    default = launch(world, *args, "--redispatch", **stale)
    assert "env -u CLAUDE_CONFIG_DIR -u ORCA_CLAUDE_INJECTED_CONFIG_DIR" in default.stdout
    assert _trusted(tmp_path / "home/.claude.json", repo)


def test_missing_account_folder_stops_before_any_workspace(world, tmp_path):
    """Bug: a selection without its folder starts the worker on another account."""
    repo = target(tmp_path / "repo")
    _selection(world).write_text(f"{tmp_path / 'accounts/gone/home'}\n")
    refused = launch(
        world, str(repo), "example-client", "example-client-one", "--tool", "claude", ok=False
    )
    assert f"{tmp_path / 'accounts/gone/home'} is not an existing directory" in refused.stderr
    assert "System default in Orca" in refused.stderr
    assert not (repo / ".worktrees/example-client-one").exists()
    assert not (tmp_path / "home/.claude.json").exists()


def _slot_launch(monkeypatch, world: Machine, repo: Path, switch: str):
    """A slot launch whose stack setup runs while the operator selects another account."""
    for key in set(os.environ) - set(world.env):
        monkeypatch.delenv(key)
    for key, value in world.env.items():
        monkeypatch.setenv(key, value)
    monkeypatch.setattr(sys, "stdin", io.TextIOWrapper(io.BytesIO(KICKOFF.encode())))
    if switch == "gone":
        selected = world.root / "accounts/gone/home"
        hook = lambda launch: _selection(world).write_text(f"{selected}\n")  # noqa: E731
    else:
        hook = lambda launch: _select(world, switch)  # noqa: E731
    argv = [str(repo), "example-client", "example-client-one", "--tool", "claude"]
    return cli.run(argv, prepared=hook)


def test_a_slot_launch_starts_on_the_account_selected_after_its_setup(
    world, tmp_path, monkeypatch, capsys
):
    """Bug: a switch during a slot's stack setup still starts the worker on the old account."""
    repo = target(tmp_path / "repo")
    _select(world, "first")
    assert _slot_launch(monkeypatch, world, repo, "second") == (0, False)
    second = world.root / "accounts/second/home"
    marked = "env CLAUDE_CONFIG_DIR='{0}' ORCA_CLAUDE_INJECTED_CONFIG_DIR='{0}'"
    assert marked.format(second) in capsys.readouterr().out
    assert _trusted(second / ".claude.json", repo)


def test_a_slot_launch_refuses_a_missing_folder_selected_during_its_setup(
    world, tmp_path, monkeypatch, capsys
):
    """Bug: a switch to a missing folder during setup starts the worker on the old account."""
    repo = target(tmp_path / "repo")
    _select(world, "first")
    code, _ = _slot_launch(monkeypatch, world, repo, "gone")
    out = capsys.readouterr()
    assert code != 0
    assert "accounts/gone/home is not an existing directory" in out.err
    assert "plot-session: launch skipped" not in out.out
