from pathlib import Path

from tests.integration.install.installer_helpers import environment, install, project, worktree
from tests.integration.launch.helpers import declare, executable, launch, machine, target

# Lists one live terminal, the owner's, as Orca's terminal list reports it.
ORCA_LIST = """#!/bin/sh
echo '{"ok": true, "result": {"truncated": false, "terminals": [{"handle": "term_owner"}]}}'
"""


def _launch_proof(tmp_path, owner):
    """A shipping-allowed plot, so only the proof role can turn native approval on."""
    world = machine(tmp_path)
    plots = declare(tmp_path / "plots-declared", "example-app", "committed", commit="allow")
    declaration = plots / "example-app/plot.toml"
    declaration.write_text(
        declaration.read_text().replace('commit = "allow"', 'commit = "allow"\nshipping = "allow"')
    )
    repo = target(tmp_path / "repo")
    world.state.mkdir(parents=True, exist_ok=True)
    if owner != "missing":
        handle = "term_gone" if owner == "closed" else "term_owner"
        (world.state / "owner-1.orca").write_text(handle + "\n")
    orca = executable(tmp_path / "orca", ORCA_LIST)
    named = "" if owner == "empty" else "owner-1"
    result = launch(
        world, str(repo), "example-app", "example-app-proof", "--proof-for", named, ok=None,
        PLOT_DECLARATIONS=str(plots), PLOT_SESSION_ORCA=str(orca),
    )  # fmt: skip
    if owner == "live":
        bypass = launch(
            world, str(repo), "example-app", "example-app-proof", "--redispatch", "--tool", "codex",
            "--", "-c", 'hooks={}', ok=None,
            PLOT_DECLARATIONS=str(plots), PLOT_SESSION_ORCA=str(orca),
        )  # fmt: skip
        assert bypass.returncode != 0 and "override Slopmeister-owned" in bypass.stderr
    return result, repo


def role_workspace(root: Path, role: str, unattended: bool = False) -> Path:
    if role == "proof":
        result, repo = _launch_proof(root, "live")
        assert result.returncode == 0, result.stderr
        return repo / ".worktrees/example-app-proof"
    root.mkdir()
    env, repo = environment(root), project(root / "project")
    if unattended:
        plot = root / "plots/example-app/plot.toml"
        plot.write_text(plot.read_text().replace("[target]\n", "[target]\nunattended = true\n", 1))
    workspace = worktree(repo, role)
    install(env, "--prepare", "example-app", workspace)
    return workspace
