"""The slopmeister plot replaces a foreign agreement locally and grants its files to each tool."""

import json
import os
from pathlib import Path

import pytest

from slopmeister.install.roles import BYPASS, TERMINAL_INPUT
from tests.integration.launch.helpers import (
    ROOT,
    codex_writable,
    launch,
    machine,
    target,
    temporary_roots,
)
from tests.support.repos import git

ALLOW = (
    b"Agent commit permission for this plot is allow. Agent commits are allowed in this "
    b"session's repository. This grants no push, merge or other remote write.\nAgent shipping "
    b"permission for this session is allow. Ordinary push and PR create/update are allowed only "
    b"for the saved repository and current non-default task branch through deliver. The helper "
    b"refuses main and the default branch. On another forge its push-only command pushes the "
    b"branch recorded at launch and new pre-release tags at HEAD. After a deliver refusal, fix the "
    b"cause it names or report it, never push the "
    b"branch directly with git push. Merge and harvest remain operator-controlled, and in some "
    b"plots the operator's acceptance orders them.\nHypergrowth acceptance for this plot is "
    b"proof, as the Hypergrowth rule of the plot-session skill defines it.\n"
)


def _claude(line: str, worktree: Path, granted: list[str], temporary: set[str]) -> None:
    """Claude receives file grants through its access settings, never as project directories."""
    access = json.loads((worktree / ".claude/access-settings.json").read_text())
    project = json.loads((worktree / ".claude/settings.json").read_text())
    assert set(granted) <= set(access["permissions"]["additionalDirectories"])
    assert "permissions" not in project
    assert {path + "/**" for path in granted} <= set(project["claudeMdExcludes"])
    assert f"--settings '{worktree}/.claude/access-settings.json'" in line
    assert "--add-dir" not in line


def _codex(line: str, worktree: Path, granted: list[str], temporary: set[str]) -> None:
    """Codex receives exactly its grants through the workspace project config, never a flag."""
    assert codex_writable(worktree) == {*granted, *temporary, str(worktree / ".slopmeister-tmp")}
    assert "--add-dir" not in line


@pytest.mark.parametrize(("tool", "grants"), [("claude", _claude), ("codex", _codex)])
def test_plot_grants_reach_each_tool(tmp_path, tool, grants):
    """Bug: a slopmeister worker loses its main-checkout or vault access, keeps the foreign
    agreement, rewrites the index, or cannot commit the application change it was allowed."""
    world = machine(tmp_path)
    declaration = world.root / "plots/slopmeister/plot.toml"
    declaration.write_text(
        declaration.read_text().replace("[target]\n", "[target]\nunattended = true\n")
    )
    repo = target(tmp_path / "repo")
    (repo / "AGENTS.md").write_text("foreign agreement\n")
    git(repo, "add", "AGENTS.md")
    git(repo, "commit", "-q", "-m", "agreement")
    result = launch(world, str(repo), "slopmeister", "slopmeister-s1", "--tool", tool)
    worktree = repo / ".worktrees/slopmeister-s1"
    render = (ROOT / "dist/codex/plots/slopmeister.md").read_bytes()
    vault_command = Path(world.env["HOME"]) / ".vault-git/bin/slopmeister-vault"
    assert (
        (worktree / "AGENTS.md").read_bytes()
        == render
        + b"\n"
        + ALLOW
        + f"Use {vault_command} commit for named vault commits.\n".encode()
        + (
            f"Check a vault note before you edit it with {vault_command.parent}/vaultgit "
            "status --porcelain --untracked-files=all -- <path>.\n"
        ).encode()
        + f"{TERMINAL_INPUT}\n{BYPASS}\n".encode()
    )
    assert git(worktree, "show", ":AGENTS.md") == "foreign agreement\n"
    assert git(repo, "status", "--porcelain") == git(worktree, "status", "--porcelain") == ""
    git(worktree, "commit", "-q", "--allow-empty", "-m", "allowed")
    granted = [os.path.realpath(repo), os.path.realpath(world.vault)]
    grants(result.stdout, worktree, granted, temporary_roots(worktree))
