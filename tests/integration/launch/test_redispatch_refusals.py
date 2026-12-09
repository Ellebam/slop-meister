"""Redispatch refuses a damaged or foreign workspace and repairs nothing while it refuses."""

import os
from pathlib import Path

import pytest

from slopmeister.launch import workspace as launch_workspace
from slopmeister.removal import remove_tree
from tests.integration.launch.helpers import launch, launch_here, snapshot, target
from tests.integration.launch.test_redispatch import CONFIG_REFUSED, Scene, _prepared, _state_dir
from tests.support.repos import git


def _remove(relative: str, state: bool = False):
    def damage(scene: Scene) -> dict[str, str]:
        path = (_state_dir(scene) if state else scene.wt) / relative
        remove_tree(path) if path.is_dir() else path.unlink()
        return {}

    return damage


def _link(relative: str):
    def damage(scene: Scene) -> dict[str, str]:
        path, held = scene.wt / relative, scene.world.root / "held"
        path.rename(held)
        path.symlink_to(held)
        return {}

    return damage


def _env(key: str, value: str):
    def damage(scene: Scene) -> dict[str, str]:
        (scene.world.root / "a-file").write_text("not a directory\n")
        return {key: value.format(wt=scene.wt, tmp=scene.world.root)}

    return damage


def _git(*args: str):
    def damage(scene: Scene) -> dict[str, str]:
        git(scene.wt, "-c", "core.hooksPath=/dev/null", *args)
        return {}

    return damage


def _kickoff_directory(scene: Scene) -> dict[str, str]:
    kickoff = scene.world.state / f"{scene.wt.name}.md"
    kickoff.unlink()
    kickoff.mkdir()
    return {}


def _command_fifo(scene: Scene) -> dict[str, str]:
    command = scene.world.state / f"{scene.wt.name}.command"
    command.unlink()
    os.mkfifo(command)
    return {}


def _foreign(scene: Scene) -> dict[str, str]:
    remove_tree(scene.wt)
    git(target(scene.world.root / "foreign"), "worktree", "add", "-q", "-b", "x", str(scene.wt))
    return {}


def _unregistered(scene: Scene) -> dict[str, str]:
    remove_tree(scene.wt)
    scene.wt.mkdir()
    return {}


def _scratch_open(scene: Scene) -> dict[str, str]:
    (scene.wt / ".slopmeister-tmp").chmod(0o755)
    return {}


def _empty_metadata(scene: Scene) -> dict[str, str]:
    (_state_dir(scene) / "state.json").write_text("{}\n")
    return {}


def _permission_changed(scene: Scene) -> dict[str, str]:
    declared = Path(scene.world.env["PLOT_DECLARATIONS"]) / "example-client/plot.toml"
    declared.write_text(declared.read_text().replace('"allow"', '"deny"'))
    return {}


def _paragraph_removed(scene: Scene) -> dict[str, str]:
    agreement = scene.wt / "AGENTS.md"
    lines = agreement.read_text().splitlines(keepends=True)
    agreement.write_text("".join(line for line in lines if "Agent commit permission" not in line))
    return {}


REFUSALS = [
    ("inject", _remove("."), "existing workspace not found"),
    ("inject", _remove("AGENTS.md"), "incomplete"),
    ("inject", _remove(".agents/skills/sow"), "saved session configuration"),
    ("inject", _remove(".agents/skills/sow/SKILL.md"), CONFIG_REFUSED),
    ("inject", _remove(".claude/access-settings.json"), CONFIG_REFUSED),
    ("inject", _remove("state.json", state=True), CONFIG_REFUSED),
    ("inject", _empty_metadata, CONFIG_REFUSED),
    ("inject", _link(".agents/skills/sow/SKILL.md"), CONFIG_REFUSED),
    ("inject", _env("PLOT_SESSION_STATE_DIR", "{wt}/state"), "inside the adopted workspace"),
    ("inject", _env("CLAUDE_CONFIG_DIR", "{wt}/account"), "inside the adopted workspace"),
    ("inject", _env("PLOT_SESSION_WORKTREE_FILE", "{tmp}/a-file"), "do not pass PLOT_SESSION"),
    ("inject", _env("PLOT_SESSION_STATE_DIR", "{tmp}/a-file"), "state path is not a directory"),
    ("inject", _kickoff_directory, "output path is not a regular file"),
    ("inject", _command_fifo, "output path is not a regular file"),
    ("inject", _git("checkout", "-q", "--detach"), "must have branch example-client-worker"),
    ("inject", _git("checkout", "-qb", "wrong"), "must have branch example-client-worker"),
    ("inject", _link("."), "symlinked workspace"),
    ("inject", _foreign, "belongs to a different repository"),
    ("inject", _unregistered, "worktree root"),
    ("inject", _permission_changed, "report the refusal to the operator"),
    ("inject", _paragraph_removed, "saved session configuration"),
    ("inject", _scratch_open, "private owned directory"),
    ("inject", _remove(".slopmeister-tmp"), "private owned directory"),
    ("inject", _link(".slopmeister-tmp"), "private owned directory"),
    ("directory", _env("SLOPMEISTER_VAULT", "{tmp}/no-vault"), "vault not found at"),
    ("directory", _git("init", "-q"), "session directory lies inside a git repository"),
]


@pytest.mark.parametrize(("mode", "damage", "message"), REFUSALS)
def test_damaged_workspace_is_refused_unrepaired(tmp_path, mode, damage, message):
    """Bug: redispatch adopts a damaged or foreign workspace, or repairs it while refusing."""
    scene = _prepared(tmp_path, mode)
    env = damage(scene)
    before = snapshot(tmp_path)
    result = launch(scene.world, *scene.args, "--redispatch", ok=False, **env)
    assert message in result.stderr
    assert snapshot(tmp_path) == before


def test_scratch_is_refused_before_the_install_check_refreshes(tmp_path, monkeypatch):
    """Bug: the install check refreshes service actions under a scratch redispatch refuses."""
    scene = _prepared(tmp_path, "committed")
    _scratch_open(scene)
    installs = []
    monkeypatch.setattr(launch_workspace, "_install", lambda *call: installs.append(call))
    assert launch_here(monkeypatch, scene.world, *scene.args, "--redispatch") == 1
    assert installs == []
