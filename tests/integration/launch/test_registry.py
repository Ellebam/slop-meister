"""Every committed plot declaration prepares, so no substitute declaration hides a broken row."""

import csv
import os
import subprocess

import pytest

from tests.integration.launch.helpers import CLI, ROOT, launch, machine, target


def _rows() -> list[list[str]]:
    env = {key: value for key, value in os.environ.items() if key != "PLOT_DECLARATIONS"}
    listed = subprocess.run(
        [str(CLI), "plots", "--list"], env=env, capture_output=True, text=True, check=True
    )
    return [
        row for line in listed.stdout.splitlines() if (row := line.split("\t"))[1] != "template"
    ]


def _skills() -> list[str]:
    with (ROOT / "dist/manifest.tsv").open() as stream:
        return [
            row["name"] for row in csv.DictReader(stream, delimiter="\t") if row["kind"] == "skill"
        ]


@pytest.mark.parametrize("row", _rows(), ids=lambda row: row[0])
def test_every_registry_row_prepares(tmp_path, row):
    """Bug: a real plot cannot launch, or a directory session gets the wrong agreement, no notes
    file, a Git repository around it, or procedures it cannot read."""
    world = machine(tmp_path)
    plot, mode = row[0], row[1]
    name = f"{plot}-registry"
    if mode != "-":
        repo = target(tmp_path / "repo")
        launch(world, str(repo), plot, name)
        assert (repo / ".worktrees" / name / "AGENTS.md").is_file()
        return
    launch(world, plot, name)
    directory = world.sessions / name
    for tool, agreement in (("claude", "CLAUDE.md"), ("codex", "AGENTS.md")):
        render = (ROOT / f"dist/{tool}/plots/{plot}.md").read_bytes()
        delivered = (directory / agreement).read_bytes()
        assert delivered.startswith(render + b"\n")
        policy = delivered[len(render) :]
        assert b"nothing to commit" in policy
        assert b"No push or PR write" in policy
    assert (directory / f"{name}-NOTES.md").read_bytes() == b""
    inside = subprocess.run(
        ["git", "-C", str(directory), "rev-parse", "--git-dir"], capture_output=True
    )
    assert inside.returncode != 0
    for skill in _skills():
        for native in (".claude", ".agents"):
            path = directory / native / "skills" / skill
            assert not path.is_symlink() and os.access(path / "SKILL.md", os.R_OK), path


@pytest.mark.parametrize("value", [None, ""])
def test_unset_and_empty_environment_paths_use_normal_launch_defaults(tmp_path, value):
    """An empty path must not select the current directory or a different native store."""
    from pathlib import Path

    world = machine(tmp_path)
    for name in ("PLOT_DECLARATIONS", "PLOT_SESSION_ROOT", "CODEX_HOME"):
        if value is None:
            world.env.pop(name, None)
        else:
            world.env[name] = value
    name = "slopmeister-default-paths"
    result = launch(world, "slopmeister", name, "--directory", "--tool", "codex")
    home = Path(world.env["HOME"])
    workspace = home / ".slopmeister/sessions" / name
    assert f"session directory ready at {workspace}" in result.stdout
    assert (
        (workspace / "AGENTS.md")
        .read_bytes()
        .startswith((ROOT / "dist/codex/plots/slopmeister.md").read_bytes())
    )
    import tomllib

    trusted = tomllib.loads((home / ".codex/config.toml").read_text())["projects"]
    assert trusted[str(workspace)]["trust_level"] == "trusted"


def test_directory_staged_file_is_copied_without_becoming_a_slot_allocation(tmp_path):
    """Directory preparation must not record a staged attachment as a repository slot."""
    import json

    world = machine(tmp_path)
    staged = tmp_path / "attachment.env"
    staged.write_text("SYNTHETIC=1\n")
    name = "example-client-directory-attachment"
    launch(world, "example-client", name, "--directory", PLOT_SESSION_WORKTREE_FILE=str(staged))
    workspace = world.sessions / name
    assert (workspace / staged.name).read_bytes() == staged.read_bytes()
    state = json.loads((workspace / ".slopmeister-config/state.json").read_text())
    assert state["allocation"] is None
