"""The declared permission reaches native policy on fresh launch and redispatch."""

import json
import subprocess
import sys
import tomllib

import pytest

from slopmeister.install.roles import (
    HOUSEKEEPING,
    HOUSEKEEPING_EXCEPTION,
    PROOF_OWNER_EXCEPTION,
    PROOF_SOFT_DENY,
    WEEKLY,
)
from slopmeister.threads.census.report import DELIVERED_MARKS
from tests.integration.install.helpers import rule_decisions
from tests.integration.install.installer_helpers import git_result
from tests.integration.launch.helpers import ROOT, declare, executable, launch, machine, target
from tests.support.proof_launch import ORCA_LIST, _launch_proof
from tests.support.repos import git


@pytest.mark.parametrize("unattended", [False, True])
@pytest.mark.parametrize("permission", ["allow", "deny"])
@pytest.mark.parametrize("delivery", ["inject", "committed"])
def test_declared_permission_reaches_native_policy_without_blocking_operator_git(
    tmp_path, delivery, permission, unattended
):
    """Bug: deny blocks operator Git, or a launch or redispatch keeps a native Git menu in an
    unattended plot or drops it from an ask-first plot."""
    world = machine(tmp_path)
    opt_in = {"unattended": "true"} if unattended else {}
    plots = declare(
        tmp_path / "plots-declared", "example-client", delivery, commit=permission, **opt_in
    )
    repo = target(tmp_path / "repo")
    worktree = repo / ".worktrees/example-client-worker"
    for entry in ((), ("--redispatch",)):
        launch(
            world,
            str(repo),
            "example-client",
            "example-client-worker",
            *entry,
            PLOT_DECLARATIONS=str(plots),
        )
        head = git(worktree, "rev-parse", "HEAD")
        (worktree / "application.txt").write_text(f"{entry}\n")
        git(worktree, "add", "application.txt")
        result = git_result(worktree, "commit", "-m", "application")
        assert result.returncode == 0, result.stderr
        assert git(worktree, "rev-parse", "HEAD") != head
        policy = (worktree / ".codex/rules/git-permission.rules").read_text()
        assert ('decision="prompt"' in policy) is not unattended
        access = json.loads((worktree / ".claude/access-settings.json").read_text())
        assert ("$defaults" in access["autoMode"]["soft_deny"]) is not unattended
        assert bool(access["permissions"].get("ask")) is not unattended
        rules = (worktree / ".codex/rules/permissions.rules").read_text()
        decision = "forbidden" if unattended else "prompt"
        assert f'prefix_rule(pattern=["glab", "api"], decision="{decision}"' in rules
        for agreement in ("AGENTS.md", "CLAUDE.md"):
            paragraph = f"Agent commit permission for this plot is {permission}"
            assert paragraph in (worktree / agreement).read_text()


@pytest.mark.parametrize("acceptance", [None, "by-risk", "fast"])
def test_declared_hypergrowth_acceptance_reaches_the_session_rules(tmp_path, acceptance):
    """Bug: a plot's acceptance never reaches its sessions, or a typo launches on a default."""
    world = machine(tmp_path)
    values = {"acceptance": acceptance} if acceptance else {}
    plots = declare(tmp_path / "plots-declared", "example-client", "inject", **values)
    repo = target(tmp_path / "repo")
    result = launch(
        world,
        str(repo),
        "example-client",
        "example-client-worker",
        ok=acceptance != "fast",
        **{"PLOT_DECLARATIONS": str(plots)},
    )
    if acceptance == "fast":
        assert (
            "example-client/plot.toml: hypergrowth.acceptance: required string, expected proof"
            in (result.stderr)
        )
        assert not (repo / ".worktrees").exists()
        return
    line = f"Hypergrowth acceptance for this plot is {acceptance or 'proof'},"
    for agreement in ("AGENTS.md", "CLAUDE.md"):
        assert line in (repo / ".worktrees/example-client-worker" / agreement).read_text()


SEND = "/usr/bin/orca-ide terminal send"


@pytest.mark.parametrize("directory", [True, False])
def test_worker_role_reaches_both_tools_and_survives_redispatch(tmp_path, directory):
    """Bug: a worker gains launch or terminal-send authority by rule, or a redispatch drops the
    role text that reaches both tools and workspace kinds."""
    world = machine(tmp_path)
    plots = declare(tmp_path / "plots-declared", "example-app", "committed", commit="allow")
    repo = target(tmp_path / "repo")
    repository = () if directory else (str(repo),)
    kind = ("--directory",) if directory else ()
    worktree = (
        world.sessions / "example-app-worker"
        if directory
        else repo / ".worktrees/example-app-worker"
    )
    global_bytes = (ROOT / "plots/home/global.md").stat().st_size
    for entry in ((), ("--redispatch",)):
        args = (*repository, "example-app", "example-app-worker", *kind, *entry)
        launch(world, *args, PLOT_DECLARATIONS=str(plots))
        assert_role_and_peer_delivery(worktree)
        limit = tomllib.loads((worktree / ".codex/config.toml").read_text())[
            "project_doc_max_bytes"
        ]
        assert (worktree / "AGENTS.md").stat().st_size + global_bytes + 2 <= limit
        access = json.loads((worktree / ".claude/access-settings.json").read_text())
        allow = access["autoMode"].get("allow", [])
        assert not [rule for rule in allow if rule.startswith("Declared manager")]
        assert f"Bash(task --dir {ROOT} plot-session -- *)" not in access["permissions"]["allow"]
        assert "allow" not in rule_decisions(worktree, SEND)


@pytest.mark.parametrize("role", ["", "--weekly-update", "--weekly-housekeeping"])
def test_weekly_authority_comes_only_with_its_flag_and_survives_redispatch(tmp_path, role):
    """Bug: a worker gets a weekly role's authority by default or from the other weekly flag,
    or a redispatch drops it."""
    for limit in ("--force only after", "no merge, force push, terminal input", "no answer to"):
        assert limit in HOUSEKEEPING_EXCEPTION
    world = machine(tmp_path)
    plots = declare(
        tmp_path / "plots-declared", "example-app", "committed", commit="allow", unattended="true"
    )
    repo = target(tmp_path / "repo")
    worktree = repo / ".worktrees/example-app-worker"
    roles = {
        "--weekly-update": (WEEKLY, None),
        "--weekly-housekeeping": (HOUSEKEEPING, HOUSEKEEPING_EXCEPTION),
    }
    for entry in ((role,) if role else (), ("--redispatch",)):
        launch(
            world,
            str(repo),
            "example-app",
            "example-app-worker",
            *entry,
            PLOT_DECLARATIONS=str(plots),
        )
        text = (worktree / "CLAUDE.md").read_text()
        access = json.loads((worktree / ".claude/access-settings.json").read_text())
        for flag, (agreement, exception) in roles.items():
            assert (agreement in text) is (flag == role)
            if exception:
                assert (exception in access["autoMode"]["allow"]) is (flag == role)
    # The four actions, in order, as numbered lines of the delivered text.
    assert [line.split(".")[0] for line in HOUSEKEEPING.splitlines()[1:5]] == list("1234")
    assert HOUSEKEEPING.splitlines()[5].startswith("End with one done report")


def assert_role_and_peer_delivery(worktree):
    for agreement, native, tool in (
        ("AGENTS.md", ".agents", "codex"),
        ("CLAUDE.md", ".claude", "claude"),
    ):
        text = (worktree / agreement).read_text()
        assert DELIVERED_MARKS[0] in text
        assert "Peer messages use the plot-session skill's communicate.md" in text
        assert "The launcher prepares your local task inbox before the model starts" in text
        assert "check to read and process message bodies" in text
        assert (worktree / native / "skills/plot-session/communicate.md").read_bytes() == (
            ROOT / f"dist/{tool}/skills/plot-session/communicate.md"
        ).read_bytes()
        assert "### Working practices" not in text


@pytest.mark.parametrize("owner", ["live", "closed", "missing", "empty"])
def test_proof_session_binds_its_live_owner_and_never_ships(tmp_path, owner):
    """Bug: a proof session trusts a reusable owner name or ships on its word."""
    result, repo = _launch_proof(tmp_path, owner)
    worktree = repo / ".worktrees/example-app-proof"
    if owner != "live":
        assert result.returncode != 0 and not worktree.exists()
        refusal = {"empty": "--proof-for needs a name"}.get(owner, "--proof-for owner-1 needs")
        assert refusal in result.stderr
        return
    assert result.returncode == 0, result.stderr
    metadata = repo / ".git/worktrees/example-app-proof/slopmeister-config"
    state = json.loads((metadata / "state.json").read_text())
    assert state["proof_owner"] == {"name": "owner-1", "handle": "term_owner"}
    assert state["shipping"] == "deny"
    for agreement in ("AGENTS.md", "CLAUDE.md"):
        assert "disposable proof session for owner-1" in (worktree / agreement).read_text()
    mode = json.loads((worktree / ".claude/access-settings.json").read_text())["autoMode"]
    assert PROOF_SOFT_DENY in mode["soft_deny"] and PROOF_OWNER_EXCEPTION not in mode["allow"]
    for prefix in (SEND, "gh pr merge", "gh issue comment", "glab mr create", "gh run rerun"):
        assert rule_decisions(worktree, prefix) == ("deny", "forbidden"), prefix
    assert rule_decisions(worktree, "gh pr view") == ("allow", "allow")
    shipped = subprocess.run(
        [sys.executable, str(metadata / "config-install.py"), "--verify-shipping"],
        cwd=worktree,
        capture_output=True,
        text=True,
        timeout=30,
    )
    assert shipped.returncode != 0 and "a proof session never ships" in shipped.stderr


def test_fresh_launch_refuses_a_name_whose_recorded_terminal_is_live(tmp_path):
    """Bug: a second fresh launch reused a live Codex session's name and overwrote its record."""
    world = machine(tmp_path)
    world.state.mkdir(parents=True, exist_ok=True)
    record = world.state / "example-app-owner.orca"
    record.write_text("term_owner\n")
    orca = executable(tmp_path / "orca", ORCA_LIST)
    result = launch(
        world, "example-app", "example-app-owner", "--directory", "--tool", "codex", ok=None,
        PLOT_SESSION_ORCA=str(orca),
    )  # fmt: skip
    assert result.returncode != 0 and "already carries" in result.stderr
    assert record.read_text() == "term_owner\n"
    assert not (world.sessions / "example-app-owner").exists()
