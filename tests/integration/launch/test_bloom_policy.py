"""Both tools attempt Grove publication in owned, customer and Git-free sessions."""

import json
from pathlib import Path
import subprocess
import sys

import pytest

from tests.integration.launch.helpers import ROOT, declare, launch, machine, snapshot, target
from tests.support.bloom import publish_args
from tests.support.repos import git


def publish_ignored_page(world, owner, helper):
    baseline = git(owner, "status", "--porcelain")
    exclude = Path(
        git(owner, "rev-parse", "--path-format=absolute", "--git-path", "info/exclude").strip()
    )
    with exclude.open("a") as stream:
        stream.write("\n/bloom-example.html\n")
    page = owner / "bloom-example.html"
    page.write_text("<!doctype html><title>Example</title>Example")
    result = subprocess.run(
        [sys.executable, str(helper), *publish_args(owner, page, world.root / "absent")],
        cwd=world.root,
        env=world.env,
        capture_output=True,
        text=True,
    )
    assert result.returncode == 0 and result.stdout.strip() == str(page)
    assert "Grove unavailable; no verified Grove link" in result.stderr
    assert git(owner, "check-ignore", str(page))
    assert git(owner, "status", "--porcelain") == baseline == ""


@pytest.mark.parametrize("plot,permission", [("slopmeister", "allow"), ("example-notes", "deny")])
@pytest.mark.parametrize("tool,tree", [("claude", ".claude"), ("codex", ".agents")])
def test_fixed_bloom_attempts_publication_independently_of_git_permission(
    tmp_path, plot, permission, tool, tree
):
    world = machine(tmp_path)
    if permission == "deny":
        declare(tmp_path / "plots", plot, "inject", commit="deny", tasks="vault")
    repo = target(tmp_path / "repo")
    name = f"{plot}-bloom-example"
    launch(world, str(repo), plot, name, "--tool", tool)
    owner = repo / ".worktrees" / name
    state_dir = owner / git(owner, "rev-parse", "--git-dir").strip()
    state = json.loads((state_dir / "slopmeister-config/state.json").read_text())
    assert state["commit"] == permission and state["worktree"] == str(owner)
    helper = owner / tree / "skills/bloom/scripts/bloom.py"
    assert state["snapshot"] in helper.read_text()
    publish_ignored_page(world, owner, helper)


@pytest.mark.parametrize("tool,tree", [("claude", ".claude"), ("codex", ".agents")])
def test_directory_child_artifact_preserves_session_and_vault(tmp_path, tool, tree):
    world = machine(tmp_path)
    launch(world, "example-client", "example-client-bloom-directory", "--directory", "--tool", tool)
    session = world.sessions / "example-client-bloom-directory"
    vault_before = snapshot(world.vault)
    owner = session / "bloom"
    owner.mkdir(mode=0o700)
    git(owner, "init", "-q")
    publish_ignored_page(world, owner, session / tree / "skills/bloom/scripts/bloom.py")
    result = subprocess.run(
        [
            str(ROOT / "bin/slopmeister"),
            "install",
            "--check",
            "example-client",
            str(session),
            "--grant",
            str(world.vault),
        ],
        cwd=world.root,
        env=world.env,
        capture_output=True,
        text=True,
    )
    assert result.returncode == 0, result.stdout + result.stderr
    assert "Slopmeister configuration verified" in result.stdout
    assert not (session / ".git").exists()
    assert snapshot(world.vault) == vault_before
