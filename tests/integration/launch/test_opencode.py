"""An OpenCode worker starts with Slopmeister's instructions, deny rules and the exact kickoff."""

import fnmatch
import json
import os
from pathlib import Path
import shlex
import shutil
import signal
import subprocess
import sys

import pytest

from slopmeister.launch.model import INBOX_NOTICE
from tests.integration.launch.helpers import launch, live_tool, reported
from tests.support.opencode_fake import launch_world
from tests.support.repos import git

DELIVER = 'python3 "/w/Clone (x)/.agents/skills/deliver/scripts/deliver.py" --push-only'
QUOTED_PATHS = ('git -C "/w/Clone (x)/wt" push', "git -C '/w/wt' 'push'")

RECORDER = (
    "#!/usr/bin/env python3\nimport json, os, sys\n"
    "keys = ('OPENCODE_DISABLE_CLAUDE_CODE', 'OPENCODE_CONFIG_CONTENT', "
    "'SLOPMEISTER_SESSION_WORKSPACE', 'TMPDIR')\n"
    "record = {'argv': sys.argv[1:], 'env': {k: os.environ.get(k) for k in keys}}\n"
    "open(os.environ['MODEL_ARGS'], 'w').write(json.dumps(record))\n"
)


@pytest.mark.parametrize(
    ("permission", "replacement", "denied"),
    [
        ("commit", 'commit = "deny"', ["git commit", "git push"]),
        ("shipping", 'shipping = "deny"', ["git push"]),
        ("shipping", "", ["git push"]),
    ],
    ids=["denied-commit", "denied-shipping", "omitted-shipping"],
)
@pytest.mark.parametrize("directory", [False, True])
def test_denied_plot_permission_starts_opencode_with_its_git_denies(
    tmp_path, permission, replacement, denied, directory
):
    """Bug: a plot that denies commit or shipping refused OpenCode. OpenCode has no approval menu,
    so it refuses what Claude and Codex ask for, and the last matching key must be the deny.
    A directory session has no repository and no Git rules, as for Claude and Codex."""
    world, repo = launch_world(tmp_path, RECORDER)
    plot = tmp_path / "plots/example-client/plot.toml"
    plot.write_text(plot.read_text().replace(f'{permission} = "allow"', replacement))
    args = (
        ("example-client", "example-client-oc", "--directory")
        if directory
        else (str(repo), "example-client", "example-client-oc")
    )
    command = reported(launch(world, *args, "--tool", "opencode").stdout, "command file")
    record = tmp_path / "argv.json"
    subprocess.run(["zsh", "-f", command], env={**world.env, "MODEL_ARGS": str(record)}, check=True)
    config_text = json.loads(record.read_text())["env"]["OPENCODE_CONFIG_CONTENT"]
    # Linux limits each exec argument or environment entry to 32 pages.
    assert len(f"OPENCODE_CONFIG_CONTENT={config_text}".encode()) < 128 * 1024
    config = json.loads(config_text)
    rules = list(config["permission"]["bash"].items())
    keys = [key for key, _ in rules]
    gated = [key for key in keys if key.lstrip("?").startswith(("git", "python3"))]
    if directory:
        assert gated == []
        return
    for words in [*denied, "git -C * push", "python3 *.agents/skills/deliver/scripts/deliver.py"]:
        assert dict(rules)[words] == dict(rules)[words + " *"] == "deny", words
    assert all(value == "deny" for key, value in rules if key in gated)
    assert keys.index(gated[0]) > keys.index("*")
    assert keys[-len(gated) :] == gated

    # OpenCode matches a command with its quotes, and the last matching rule wins.
    def last(command: str) -> str:
        return [value for key, value in rules if fnmatch.fnmatchcase(command, key)][-1]

    for quoted in (*(f"git '{d.split()[1]}'" for d in denied), DELIVER, *QUOTED_PATHS):
        assert last(quoted) == "deny", quoted
    commit = "deny" if "git commit" in denied else "allow"
    assert (last("git 'status'"), last("git commit -m x")) == ("allow", commit)
    # An agent's configured rules follow the top-level ones, so each agent repeats the denies.
    for agent in ("build", "plan", "general", "explore"):
        assert all(config["agent"][agent]["permission"]["bash"][k] == "deny" for k in gated)


def test_github_body_denies_follow_opencode_agent_rules(tmp_path):
    """Bug: an opted-in launch turned every ask into allow, GitHub API body options included."""
    world, _ = launch_world(tmp_path, RECORDER)
    declared = tmp_path / "plots/example-client/plot.toml"
    declared.write_text(declared.read_text().replace("[target]\n", "[target]\nunattended = true\n"))
    result = launch(
        world, "example-client", "example-client-oc", "--directory", "--tool", "opencode"
    )
    record = tmp_path / "argv.json"
    subprocess.run(
        ["zsh", "-f", reported(result.stdout, "command file")],
        env={**world.env, "MODEL_ARGS": str(record)},
        check=True,
    )
    config = json.loads(json.loads(record.read_text())["env"]["OPENCODE_CONFIG_CONTENT"])
    bash = config["permission"]["bash"]
    assert set(config["agent"]) == {"build", "plan", "general", "explore"}
    agent = config["agent"]["build"]
    assert all(rules == agent for rules in config["agent"].values())
    # A local agent's allow comes after top-level rules. The inline agent deny must win.
    agent_rules = [*bash.items(), ("*", "allow"), *agent["permission"]["bash"].items()]
    for prefix in ("gh api", "gh api --method GET", "gh api -X GET", "gh 'api' -X GET"):
        for body in ("-F q=@dummy", "-iF q=@dummy", "'--field=q=@dummy'", "--input dummy.json"):
            for suffix in (f"{body} repos/o/r", f"repos/o/r {body}"):
                line = f"{prefix} {suffix}"
                assert [v for k, v in agent_rules if fnmatch.fnmatchcase(line, k)][-1] == "deny", (
                    line
                )
    for line in (
        "gh api --method POST repos/o/r",
        "gh api repos/o/r -X POST",
        "gh api -f q=dummy repos/o/r",
        "gh api -if q=dummy repos/o/r",
        "gh api -X GET repos/o/r --method POST",
        "gh api '-X' GET repos/o/r -f q=dummy",
    ):
        assert [v for k, v in agent_rules if fnmatch.fnmatchcase(line, k)][-1] == "deny", line
    for line in (
        "gh api repos/o/r",
        "gh api -X GET repos/o/r -f q=dummy",
        "gh 'api' -X GET repos/o/r -if q=dummy",
        "grep -F dummy",
        "xcrun simctl spawn 1234 defaults write -g AppleLanguages -array de",
        "sh -c 'xcrun simctl spawn 1234 defaults write -g AppleLanguages -array de'",
        "defaults read -g AppleLanguages",
    ):
        assert [v for k, v in agent_rules if fnmatch.fnmatchcase(line, k)][-1] == "allow", line
    for line in (
        "defaults write -g AppleLanguages -array de",
        'defaults write "NSGlobalDomain" AppleLanguages -array de',
        "defaults write '-g' AppleLanguages -array de",
        'defaults write "-globalDomain" AppleLanguages -array de',
        "defaults write '/sim/.GlobalPreferences' AppleLanguages -array de",
        "defaults delete /sim/.GlobalPreferences.plist AppleLanguages",
        "/usr/bin/defaults write -g AppleLanguages -array de",
        "env FOO=1 /usr/bin/defaults -currentHost write -g AppleLanguages -array de",
        "FOO=1 defaults write -g AppleLanguages -array de",
        "/usr/bin/defaults delete /sim/.GlobalPreferences.plist AppleLanguages",
        "sh -c 'defaults write -g AppleLanguages -array de'",
        "sh -c 'env FOO=1 /usr/bin/defaults -currentHost write -g AppleLanguages -array de'",
        "bash -c '/usr/bin/defaults write /sim/.GlobalPreferences AppleLanguages -array de'",
    ):
        assert [v for k, v in agent_rules if fnmatch.fnmatchcase(line, k)][-1] == "deny", line
    assert len(json.loads(record.read_text())["env"]["OPENCODE_CONFIG_CONTENT"]) < 131_000


@pytest.mark.parametrize("where", ["on-disk", "staged", "committed"])
@pytest.mark.parametrize("name", ["opencode.json", "opencode.jsonc", ".opencode"])
def test_project_configuration_refuses_before_preparation(tmp_path, name, where):
    """Bug: a project agent rule `"*": "allow"` comes after the launch denies and lifts them,
    also when the file is only staged, because a commit puts it in HEAD. A name with special
    characters, which Git quotes, is found too."""
    world, repo = launch_world(tmp_path, RECORDER)
    path = repo / name / "agënt (1).md" if name.startswith(".") else repo / name
    path.parent.mkdir(exist_ok=True)
    path.write_text("{}")
    if where != "on-disk":
        git(repo, "add", name)
        if where == "committed":
            git(repo, "commit", "-q", "-m", "config")
        shutil.rmtree(repo / name) if name.startswith(".") else path.unlink()
    result = launch(
        world, str(repo), "example-client", "example-client-oc", "--tool", "opencode", ok=False
    )
    assert f"OpenCode would also load {name}" in result.stderr
    assert not (repo / ".worktrees").exists()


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
    asked, gitlab = ("allow", "allow") if unattended else ("ask", "ask")
    assert ("ask" in rules.values()) is not unattended
    assert rules["gh pr merge"] == rules["gh pr merge *"] == asked
    assert rules["gh release delete"] == rules["gh release delete *"] == asked
    assert rules["glab api"] == rules["glab api --method GET *"] == gitlab
    assert rules["glab api *variables*"] == "deny"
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


def test_redispatch_keeps_the_saved_tool_and_model(tmp_path):
    """Bug: OpenCode had no recovery, a redispatch without --tool read the worker as a Claude
    worker, and one without --model started the replacement on OpenCode's default model."""
    world, repo = launch_world(tmp_path, RECORDER)
    launch(
        world,
        str(repo),
        "example-client",
        "example-client-oc",
        "--tool",
        "opencode",
        "--model",
        "p/custom",
    )
    launch(world, str(repo), "example-client", "example-client-claude")
    for name, args, message in (
        (
            "example-client-oc",
            (),
            "the saved worker runs opencode, so its recovery needs --tool opencode",
        ),
        (
            "example-client-claude",
            ("--tool", "opencode"),
            "runs claude, so its recovery needs --tool claude",
        ),
    ):
        refused = launch(world, str(repo), "example-client", name, "--redispatch", *args, ok=False)
        assert message in refused.stderr
    again = launch(
        world,
        str(repo),
        "example-client",
        "example-client-oc",
        "--redispatch",
        "--tool",
        "opencode",
    )
    tokens = shlex.split(Path(reported(again.stdout, "command file")).read_text().splitlines()[-1])
    assert tokens[tokens.index("--prompt") - 2 : tokens.index("--prompt")] == ["-m", "p/custom"]


@pytest.mark.xdist_group("launch-processes")
def test_abandon_closes_a_running_opencode_worker(tmp_path):
    """Bug: --abandon refused every OpenCode worker, so a stuck one kept its issue claim. Startup
    checks do not apply, because abandon starts nothing."""
    world, repo = launch_world(tmp_path, RECORDER)
    launch(world, str(repo), "example-client", "example-client-oc", "--tool", "opencode")
    (repo / "opencode.json").write_text("{}\n")
    worktree = repo / ".worktrees/example-client-oc"
    handoff = worktree / "handoff.md"
    handoff.write_text("Stopped.\n")
    (tmp_path / "bin/pgrep").unlink()  # the real process table
    # An unset provider key must not keep a stuck worker alive.
    config = tmp_path / "config/opencode/opencode.json"
    config.parent.mkdir(parents=True)
    config.write_text('{"provider":{"p":{"options":{"apiKey":"{env:FAKE_PROVIDER_KEY}"}}}}')
    live = live_tool(tmp_path, worktree, "opencode")
    try:
        abandon = (
            "example-client",
            "example-client-oc",
            "--tool",
            "opencode",
            "--abandon",
            "--handoff",
            str(handoff),
        )
        released = launch(world, str(repo), *abandon, XDG_CONFIG_HOME=str(tmp_path / "config"))
        assert "predecessor closed" in released.stdout
        assert live.wait(timeout=5) in (-signal.SIGTERM, 128 + signal.SIGTERM)
    finally:
        if live.poll() is None:
            os.killpg(live.pid, signal.SIGKILL)
            live.wait()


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
    launch(world, *args, FAKE_PROVIDER_KEY="set", XDG_CONFIG_HOME=xdg["XDG_CONFIG_HOME"])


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
