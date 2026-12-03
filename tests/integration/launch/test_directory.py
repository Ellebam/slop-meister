"""A directory session is a prepared folder outside Git with its agreements and a vault grant."""

import json
from pathlib import Path

import pytest

from slopmeister.install.roles import BYPASS, NIGHT_STANDING, TERMINAL_INPUT
from tests.integration.install.installer_helpers import git_result
from tests.integration.launch.helpers import (
    ROOT,
    Machine,
    codex_writable,
    declare,
    launch,
    machine,
    snapshot,
    temporary_roots,
)

AGREEMENTS = (("claude", "CLAUDE.md"), ("codex", "AGENTS.md"))


def _claude_granted(session: Path, world: Machine, output: str) -> bool:
    vault = world.vault
    access = json.loads((session / ".claude/access-settings.json").read_text())
    project = json.loads((session / ".claude/settings.json").read_text())
    return (
        str(vault.resolve()) in access["permissions"]["additionalDirectories"]
        and "permissions" not in project
        and f"{vault.resolve()}/**" in project["claudeMdExcludes"]
        and "--add-dir" not in output
    )


def _codex_granted(session: Path, world: Machine, output: str) -> bool:
    expected = {str(world.vault.resolve()), *temporary_roots(session)}
    return "--add-dir" not in output and codex_writable(session) == expected


GRANTED = {"claude": _claude_granted, "codex": _codex_granted}


@pytest.mark.parametrize("tool", ["claude", "codex"])
def test_directory_session_prepared(tmp_path, tool):
    """Bug: a vault session starts without agreements or grant, inside Git, or writes the vault."""
    world = machine(tmp_path)
    declaration = world.root / "plots/example-client/plot.toml"
    declaration.write_text(
        declaration.read_text().replace("[target]\n", "[target]\nunattended = true\n")
    )
    (world.vault / "note.md").write_text("operator record\n")
    vault = snapshot(world.vault)
    output = launch(
        world, "example-client", "example-client-ns1", "--directory", "--tool", tool
    ).stdout
    session = world.sessions / "example-client-ns1"
    assert f"session directory ready at {session}" in output
    for rendered, name in AGREEMENTS:
        source = (ROOT / f"dist/{rendered}/plots/example-client.md").read_bytes()
        vault_command = Path(world.env["HOME"]) / ".vault-git/bin/slopmeister-vault"
        delivered = (session / name).read_bytes()
        assert delivered.startswith(source + b"\n")
        policy = delivered[len(source) :]
        assert b"nothing to commit" in policy
        assert b"No push or PR write" in policy
        assert policy.endswith(
            (
                f"Use {vault_command} commit for named vault commits.\n"
                f"Check a vault note before you edit it with {vault_command.parent}/vaultgit "
                "status --porcelain --untracked-files=all -- <path>.\n"
                f"{TERMINAL_INPUT}\n{BYPASS}\n{NIGHT_STANDING}\n"
            ).encode()
        )
    assert not any((session / name).exists() for name in ("CLAUDE.local.md", "AGENTS.override.md"))
    access = json.loads((session / ".claude/access-settings.json").read_text())
    assert not any(rule.startswith("Bash(git ") for rule in access["permissions"].get("ask", []))
    assert (
        not (session / ".codex/rules/git-permission.rules").exists()
        and "approval_policy" not in (session / ".codex/config.toml").read_text()
    )
    assert (session / "example-client-ns1-NOTES.md").read_bytes() == b""
    assert git_result(session, "rev-parse", "--git-dir").returncode
    assert GRANTED[tool](session, world, output)
    assert snapshot(world.vault) == vault


@pytest.mark.parametrize("delivery", ["inject", "committed"])
def test_repository_plot_launches_as_directory(tmp_path, delivery):
    """Bug: a repository-capable plot refuses the directory form or loses its paragraph or grant."""
    world = machine(tmp_path)
    plots = str(declare(tmp_path / "plots-declared", "example-client", delivery))
    session = world.sessions / "example-client-directory"
    for entry in ((), ("--redispatch",)):
        output = launch(
            world, "example-client", "example-client-directory", *entry, PLOT_DECLARATIONS=plots
        ).stdout
        for _, name in AGREEMENTS:
            assert "nothing to commit" in (session / name).read_text()
        assert _claude_granted(session, world, output)


def _without_vault(world: Machine, **env: str) -> Machine:
    kept = {key: value for key, value in world.env.items() if key != "SLOPMEISTER_VAULT"}
    return Machine(world.root, {**kept, **env})


@pytest.mark.parametrize("tool", ["claude", "codex"])
def test_session_without_a_vault_starts_without_a_vault_grant(tmp_path, tool):
    """Bug: a user who set up no vault cannot launch, or the session receives a missing grant."""
    world = _without_vault(machine(tmp_path))
    output = launch(world, "example-client", "example-client-nv", "--directory", "--tool", tool)
    assert "no vault set up" in output.stdout
    session = world.sessions / "example-client-nv"
    access = json.loads((session / ".claude/access-settings.json").read_text())
    expected = temporary_roots(session)
    assert codex_writable(session) == expected
    assert set(access["permissions"].get("additionalDirectories", [])) == expected


def _dangling_default(world: Machine) -> dict[str, str]:
    link = world.root / "home/.slopmeister/vault"
    link.parent.mkdir()
    link.symlink_to(world.root / "gone")
    return {}


@pytest.mark.parametrize(
    "setup",
    [lambda world: {"SLOPMEISTER_VAULT": str(world.root / "no-vault")}, _dangling_default],
    ids=["variable", "dangling-link"],
)
def test_a_named_vault_that_is_missing_still_stops_the_launch(tmp_path, setup):
    """Bug: a vault the operator named but lost is silently replaced by a session without one."""
    world = _without_vault(machine(tmp_path))
    world = _without_vault(world, **setup(world))
    result = launch(world, "example-client", "example-client-nv", "--directory", ok=False)
    assert "vault not found at" in result.stderr
    assert not (world.sessions / "example-client-nv").exists()


def test_a_default_vault_that_cannot_be_inspected_still_stops_the_launch(tmp_path):
    """Bug: a vault behind a folder without search permission is taken for no vault at all."""
    world = _without_vault(machine(tmp_path))
    parent = world.root / "home/.slopmeister"
    (parent / "vault").mkdir(parents=True)
    parent.chmod(0o600)
    try:
        result = launch(world, "example-client", "example-client-nv", "--directory", ok=False)
    finally:
        parent.chmod(0o700)
    assert "vault not found at" in result.stderr
    assert not (world.sessions / "example-client-nv").exists()
