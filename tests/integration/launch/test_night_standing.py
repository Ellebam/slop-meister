"""Every session of an unattended plot gets the standing Night mode grant unless its plot declares
it off, never a proof session or a session of an ask-first plot."""

import json

import pytest

from slopmeister.install.roles import NIGHT_STANDING, NIGHT_STANDING_EXCEPTION
from tests.integration.launch.helpers import declare, executable, launch, machine, target
from tests.support.proof_launch import ORCA_LIST


def _declared(tmp_path, value: str | None, unattended: str = "true"):
    root = tmp_path / "plots-declared"
    root.parent.mkdir(parents=True, exist_ok=True)
    plots = declare(root, "example-app", "committed", commit="allow", unattended=unattended)
    if value is not None:
        declaration = plots / "example-app/plot.toml"
        text = declaration.read_text()
        declaration.write_text(
            text.replace('tasks = "manual"\n', f'tasks = "manual"\nnight_mode = "{value}"\n')
        )
    return plots


def _delivered(worktree) -> tuple[bool, bool]:
    texts = [(worktree / name).read_text() for name in ("AGENTS.md", "CLAUDE.md")]
    access = json.loads((worktree / ".claude/access-settings.json").read_text())
    role = all(NIGHT_STANDING in text for text in texts)
    assert role or not any(NIGHT_STANDING in text for text in texts)
    return role, NIGHT_STANDING_EXCEPTION in access["autoMode"]["allow"]


@pytest.mark.parametrize(("value", "unattended"), [("off", "true"), (None, "true"), (None, "")])
def test_standing_grant_is_the_default_unless_declared_off_and_survives_redispatch(
    tmp_path, value, unattended
):
    """Bug: a plot declared off or an ask-first plot gets the grant, an unattended plot lacks it,
    or redispatch drops it."""
    for limit in ("deploys to production", "force push", "revoked", "task notes"):
        assert limit in NIGHT_STANDING + NIGHT_STANDING_EXCEPTION, limit
    world = machine(tmp_path)
    plots = _declared(tmp_path, value, unattended)
    repo = target(tmp_path / "repo")
    worktree = repo / ".worktrees/example-app-worker"
    for entry in ((), ("--redispatch",)):
        launch(
            world,
            str(repo),
            "example-app",
            "example-app-worker",
            *entry,
            PLOT_DECLARATIONS=str(plots),
        )
        assert _delivered(worktree) == (value is None and bool(unattended),) * 2


def test_proof_session_of_a_standing_plot_gets_no_grant(tmp_path):
    """Bug: a disposable proof session merges under its plot's standing grant."""
    world = machine(tmp_path)
    plots = _declared(tmp_path, None)
    repo = target(tmp_path / "repo")
    world.state.mkdir(parents=True, exist_ok=True)
    (world.state / "owner-1.orca").write_text("term_owner\n")
    orca = executable(tmp_path / "orca", ORCA_LIST)
    launch(
        world, str(repo), "example-app", "example-app-proof", "--proof-for", "owner-1",
        PLOT_DECLARATIONS=str(plots), PLOT_SESSION_ORCA=str(orca),
    )  # fmt: skip
    assert _delivered(repo / ".worktrees/example-app-proof") == (False, False)


def test_unknown_night_mode_value_refuses_the_launch(tmp_path):
    """Bug: a misspelled declaration launches with no grant or with an undefined one."""
    world = machine(tmp_path)
    plots = _declared(tmp_path, "always")
    result = launch(
        world, str(target(tmp_path / "repo")), "example-app", "example-app-worker", ok=False,
        PLOT_DECLARATIONS=str(plots),
    )  # fmt: skip
    assert "target.night_mode" in result.stderr


@pytest.mark.parametrize(("value", "unattended"), [(None, ""), ("off", "true")])
def test_redispatch_refuses_a_plot_that_withdrew_the_opt_in_or_the_grant(
    tmp_path, value, unattended
):
    """Bug: a redispatch keeps the bypass rules or the standing grant after the plot withdrew
    them, so the recovered worker keeps authority its plot no longer gives."""
    world = machine(tmp_path)
    granted = _declared(tmp_path / "granted", None)
    withdrawn = _declared(tmp_path / "withdrawn", value, unattended)
    repo = target(tmp_path / "repo")
    worktree = repo / ".worktrees/example-app-worker"
    args = (str(repo), "example-app", "example-app-worker")
    launch(world, *args, PLOT_DECLARATIONS=str(granted))
    before = (worktree / "CLAUDE.md").read_bytes()
    result = launch(world, *args, "--redispatch", ok=False, PLOT_DECLARATIONS=str(withdrawn))
    assert "unattended opt-in or Night mode changed" in result.stdout + result.stderr
    assert (worktree / "CLAUDE.md").read_bytes() == before


@pytest.mark.parametrize("role", ["proof", "housekeeping"])
@pytest.mark.parametrize("first", [None, "off"])
def test_redispatch_keeps_a_role_without_a_grant_when_only_night_mode_changes(
    tmp_path, role, first
):
    """Bug: redispatch compares the plot's Night mode instead of the grant the role received, so
    a proof or housekeeping session that never had a grant is refused when night_mode changes."""
    world = machine(tmp_path)
    granted = _declared(tmp_path / "granted", first)
    withdrawn = _declared(tmp_path / "withdrawn", "off" if first is None else None)
    repo = target(tmp_path / "repo")
    world.state.mkdir(parents=True, exist_ok=True)
    (world.state / "owner-1.orca").write_text("term_owner\n")
    orca = executable(tmp_path / "orca", ORCA_LIST)
    name = f"example-app-{role}"
    extra = ("--proof-for", "owner-1") if role == "proof" else ("--weekly-housekeeping",)
    args = (str(repo), "example-app", name)
    env = {"PLOT_SESSION_ORCA": str(orca)}
    launch(world, *args, *extra, PLOT_DECLARATIONS=str(granted), **env)
    assert _delivered(repo / ".worktrees" / name) == (False, False)
    launch(world, *args, "--redispatch", PLOT_DECLARATIONS=str(withdrawn), **env)
