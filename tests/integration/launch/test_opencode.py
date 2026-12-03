"""An OpenCode worker starts with Slopmeister's instructions, deny rules and the exact kickoff."""

import json
import os
from pathlib import Path
import subprocess
import sys

import pytest

from slopmeister.launch.model import INBOX_NOTICE
from tests.integration.launch.helpers import launch, reported
from tests.support.opencode_fake import launch_world

RECORDER = (
    "#!/usr/bin/env python3\nimport json, os, sys\n"
    "keys = ('OPENCODE_DISABLE_CLAUDE_CODE', 'OPENCODE_CONFIG_CONTENT', "
    "'SLOPMEISTER_SESSION_WORKSPACE', 'TMPDIR')\n"
    "record = {'argv': sys.argv[1:], 'env': {k: os.environ.get(k) for k in keys}}\n"
    "open(os.environ['MODEL_ARGS'], 'w').write(json.dumps(record))\n"
)


@pytest.mark.parametrize(
    ("permission", "replacement"),
    [("commit", 'commit = "deny"'), ("shipping", 'shipping = "deny"'), ("shipping", "")],
    ids=["denied-commit", "denied-shipping", "omitted-shipping"],
)
@pytest.mark.parametrize("directory", [False, True])
def test_denied_plot_permission_refuses_opencode_before_preparation(
    tmp_path, permission, replacement, directory
):
    """Bug: OpenCode bypasses the plot's denied Git policy, including a directory launch."""
    world, repo = launch_world(tmp_path, RECORDER)
    plot = tmp_path / "plots/example-client/plot.toml"
    plot.write_text(plot.read_text().replace(f'{permission} = "allow"', replacement))
    args = (
        ("example-client", "example-client-oc", "--directory")
        if directory
        else (str(repo), "example-client", "example-client-oc")
    )
    result = launch(world, *args, "--tool", "opencode", ok=False)
    assert f"{permission} permission is deny" in result.stderr
    assert "docs/opencode.md" in result.stderr
    assert not (repo / ".worktrees").exists()
    assert not world.state.exists() and not world.sessions.exists()


def started(tmp_path, kickoff="Mode: freeform", unattended=False):
    """Launch an OpenCode worker, run its command file and return what OpenCode received."""
    world, repo = launch_world(tmp_path, RECORDER)
    if unattended:
        plot = tmp_path / "plots/example-client/plot.toml"
        plot.write_text(plot.read_text().replace("[target]\n", "[target]\nunattended = true\n"))
    args = ("example-client-oc", "--tool", "opencode", "--model", "p/m")
    result = launch(world, str(repo), "example-client", *args, kickoff=kickoff)
    record = tmp_path / "argv.json"
    command = reported(result.stdout, "command file")
    subprocess.run(["zsh", "-f", command], env={**world.env, "MODEL_ARGS": str(record)}, check=True)
    return json.loads(record.read_text()), command, world, repo


def test_command_file_starts_opencode_with_owned_configuration(tmp_path):
    """Bug: OpenCode starts with the operator's Claude skills, without the permission rules,
    with --auto, or with a kickoff zsh mangled."""
    kickoff = 'Mode: freeform\n\nIt\'s "quoted" $(touch SHOULD-NOT-EXIST) `false` $HOME'
    recorded, command, world, repo = started(tmp_path, kickoff)
    worktree = repo / ".worktrees/example-client-oc"
    assert recorded["argv"] == [str(worktree), "-m", "p/m", "--prompt", kickoff + INBOX_NOTICE]
    assert not list(tmp_path.rglob("SHOULD-NOT-EXIST"))
    assert recorded["env"]["OPENCODE_DISABLE_CLAUDE_CODE"] == "1"
    assert recorded["env"]["SLOPMEISTER_SESSION_WORKSPACE"] == str(worktree)
    assert recorded["env"]["TMPDIR"] == str(worktree / ".slopmeister-tmp")
    rules = json.loads(recorded["env"]["OPENCODE_CONFIG_CONTENT"])["permission"]["bash"]
    assert rules["op read *"] == "deny"
    assert rules["gh pr view *"] == "allow"
    assert json.loads(recorded["env"]["OPENCODE_CONFIG_CONTENT"])["permission"][
        "external_directory"
    ] == {f"{world.vault}/*": "allow"}
    # Bug: OpenCode misses the global rules, so it never learns that the vault is optional.
    instructions = json.loads(recorded["env"]["OPENCODE_CONFIG_CONTENT"])["instructions"]
    assert instructions == [str(Path(world.env["HOME"]) / ".codex/AGENTS.md")]
    assert "--auto" not in Path(command).read_text()


@pytest.mark.parametrize("unattended", [False, True], ids=["ask-first", "unattended"])
def test_opencode_asks_first_unless_its_plot_opts_in(tmp_path, unattended):
    """Bug: an OpenCode worker on an ask-first plot deletes a release without its approval,
    or an opted-in one shows a menu or runs a GitLab API call that can read a secret value."""
    recorded, *_ = started(tmp_path, unattended=unattended)
    rules = json.loads(recorded["env"]["OPENCODE_CONFIG_CONTENT"])["permission"]["bash"]
    asked, gitlab = ("allow", "deny") if unattended else ("ask", "ask")
    assert ("ask" in rules.values()) is not unattended
    assert rules["gh pr merge"] == rules["gh pr merge *"] == asked
    assert rules["gh release delete"] == rules["gh release delete *"] == asked
    assert rules["glab api"] == rules["glab api --method GET *"] == gitlab
    assert rules["*/service-actions/jira-write/entry.py"] == "deny"
    assert rules["op read *"] == "deny"
    assert rules["glab variable get"] == rules["glab variable get *"] == "deny"


def test_extra_tool_arguments_are_refused(tmp_path):
    """Bug: `-- --auto` or `-- --session <id>` weakens permissions or swaps the session."""
    world, repo = launch_world(tmp_path, RECORDER)
    for extra in (["--auto"], ["--session", "ses_x"], ["--prompt", "other"]):
        result = launch(
            world,
            str(repo),
            "example-client",
            "example-client-oc",
            "--tool",
            "opencode",
            "--",
            *extra,
            ok=False,
        )
        assert "would override Slopmeister-owned configuration: " + extra[0] in result.stderr


def test_redispatch_is_refused_until_supported(tmp_path):
    world, repo = launch_world(tmp_path, RECORDER)
    result = launch(
        world,
        str(repo),
        "example-client",
        "example-client-oc",
        "--redispatch",
        "--tool",
        "opencode",
        ok=False,
    )
    assert "not supported for OpenCode yet" in result.stderr


def test_missing_provider_variable_refuses_before_anything_starts(tmp_path):
    """Bug: the worker opens without its key and the provider answers with an opaque error page."""
    world, repo = launch_world(tmp_path, RECORDER)
    # A CI runner sets XDG_CONFIG_HOME, and OpenCode reads its configuration from there.
    home = Path(world.env["HOME"]) / ".config"
    config = home / "opencode/opencode.json"
    config.parent.mkdir(parents=True)
    config.write_text('{"provider":{"p":{"options":{"apiKey":"{env:FAKE_PROVIDER_KEY}"}}}}')
    xdg = {"XDG_CONFIG_HOME": str(home)}
    args = (str(repo), "example-client", "example-client-oc", "--tool", "opencode")
    result = launch(world, *args, ok=False, **xdg)
    assert "provider variable FAKE_PROVIDER_KEY unset" in result.stderr
    assert not (repo / ".worktrees/example-client-oc").exists()
    launch(world, *args, FAKE_PROVIDER_KEY="set", **xdg)


def test_missing_binary_refuses(tmp_path):
    world, repo = launch_world(tmp_path, RECORDER)
    (tmp_path / "bin/opencode").unlink()
    # Homebrew keeps python3 beside opencode, so the interpreter is linked in on its own.
    (tmp_path / "python").mkdir()
    (tmp_path / "python/python3").symlink_to(sys.executable)
    kept = [
        entry
        for entry in world.env["PATH"].split(os.pathsep)
        if not (Path(entry) / "opencode").exists()
    ]
    path = os.pathsep.join([str(tmp_path / "python"), *kept])
    result = launch(
        world,
        str(repo),
        "example-client",
        "example-client-oc",
        "--tool",
        "opencode",
        ok=False,
        PATH=path,
    )
    assert "opencode not found" in result.stderr
