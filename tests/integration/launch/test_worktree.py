"""A prepared worktree leaves the target clean and follows normal Git behavior."""

import os
import shutil
import subprocess

import pytest

from slopmeister.install.roles import BYPASS, NIGHT_STANDING, TERMINAL_INPUT
from tests.integration.launch.helpers import ROOT, executable, launch, machine, target
from tests.support.repos import GIT_ENV, git


def test_prepared_worktree_is_clean_untracked_and_rooted(tmp_path):
    """Bug: plot files or the worktree dirty the field checkout, or a tracking branch pushes
    to the field remote."""
    world = machine(tmp_path)
    declaration = world.root / "plots/example-app/plot.toml"
    declaration.write_text(
        declaration.read_text().replace("[target]\n", "[target]\nunattended = true\n")
    )
    repo = target(tmp_path / "repo")
    git(repo, "config", "branch.autoSetupMerge", "always")
    launch(world, str(repo), "example-app", "example-app-wt1")
    worktree = repo / ".worktrees/example-app-wt1"
    assert git(repo, "status", "--porcelain") == ""
    assert git(worktree, "status", "--porcelain", "--untracked-files=all") == ""
    command = f"{world.env['HOME']}/.vault-git/bin/slopmeister-vault"
    vault = f"Use {command} commit for named vault commits.\n".encode()
    check = f"{world.env['HOME']}/.vault-git/bin/vaultgit status --porcelain"
    check += " --untracked-files=all -- <path>."
    vault += f"Check a vault note before you edit it with {check}\n".encode()
    for tool, agreement in (("claude", "CLAUDE.md"), ("codex", "AGENTS.md")):
        render = (ROOT / f"dist/{tool}/plots/example-app.md").read_bytes()
        delivered = (worktree / agreement).read_bytes()
        assert delivered.startswith(render + b"\n")
        grants = delivered[len(render) :]
        assert b"commit permission for this plot is allow" in grants
        assert b"shipping permission for this session is allow" in grants
        assert grants.endswith(vault + f"{TERMINAL_INPUT}\n{BYPASS}\n{NIGHT_STANDING}\n".encode())
    upstream = subprocess.run(
        ["git", "-C", str(repo), "rev-parse", "--abbrev-ref", "example-app-wt1@{upstream}"],
        capture_output=True,
        env={**os.environ, **GIT_ENV},
    )
    assert upstream.returncode != 0, upstream.stdout


def test_exclude_append_is_idempotent_and_newline_safe(tmp_path):
    """Bug: every launch appends another exclude line, or glues it onto the owner's last line."""
    world = machine(tmp_path)
    repo = target(tmp_path / "repo")
    exclude = repo / ".git/info/exclude"
    exclude.write_text("their-last-line")
    launch(world, str(repo), "example-client", "example-client-wt1")
    launch(world, str(repo), "example-client", "example-client-wt2")
    lines = exclude.read_text().splitlines()
    assert "their-last-line" in lines
    assert lines.count("/.worktrees/") == 1


def test_target_checkout_hook_runs_normally(tmp_path):
    """Bug: worktree creation suppresses a repository hook through Slopmeister Git overrides."""
    world = machine(tmp_path)
    repo = target(tmp_path / "repo")
    canary = tmp_path / "canary"
    executable(repo / ".git/hooks/post-checkout", f"#!/bin/sh\ntouch '{canary}'\n")
    launch(world, str(repo), "example-client", "example-client-wt1")
    assert (repo / ".worktrees/example-client-wt1").is_dir()
    assert canary.exists()


@pytest.mark.parametrize("origin", [None, "https://example.invalid/other/scratch.git"])
def test_seed_never_contacts_origin(tmp_path, origin):
    """Bug: seed preparation reads an absent or unrelated origin and fails or leaks the target."""
    world = machine(tmp_path)
    repo = target(tmp_path / "repo")
    if origin:
        git(repo, "remote", "add", "origin", origin)
    log = tmp_path / "origin-reads"
    executable(
        tmp_path / "bin/git",
        f'#!/bin/sh\ncase " $* " in *" ls-remote "*|*" fetch "*|*" pull "*)\n'
        f"  echo \"$*\" >> '{log}'; exit 93 ;;\nesac\nexec '{shutil.which('git')}' \"$@\"\n",
    )
    launch(world, str(repo), "example-app", "example-app-seed")
    assert (repo / ".worktrees/example-app-seed/AGENTS.md").is_file()
    assert not log.exists()
