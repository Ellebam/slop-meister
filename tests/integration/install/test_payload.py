"""Installer payloads are fixed snapshots with complete native configuration."""

import hashlib
import json
from pathlib import Path
import shlex
import tomllib

from slopmeister.install import snapshot
from slopmeister.install.entries import entry_text
from slopmeister.install.payload import SHIP_ALLOW
from slopmeister.install.roles import PROOF_OWNER_EXCEPTION
from slopmeister.workstation import codex_hooks, manifest
from tests.integration.install.installer_helpers import ROOT, install, prepared, state, worktree


def test_self_cleanup_permission_binds_the_executable_and_own_workspace(installed):
    """A cleanup prefix must not also approve force, another executable or another workspace."""
    workspace = installed.workspace
    commands = [
        [str(ROOT / "bin/slopmeister"), "workspace-remove", "--self", *flags, "--", str(workspace)]
        for flags in ([], ["--stop-only"])
    ]
    access = json.loads((workspace / ".claude/access-settings.json").read_text())
    allowed = [rule for rule in access["permissions"]["allow"] if "workspace-remove" in rule]
    assert allowed == [f"Bash({shlex.join(command)})" for command in commands]
    rule = workspace / ".codex/rules/self-release.rules"
    assert rule.is_file(), "the delivered session has no protected self-release permission"
    assert all(f"pattern={json.dumps(command)}" in rule.read_text() for command in commands)
    assert rule.read_text().count('decision="allow"') == len(commands)


def test_snapshot_contains_exact_helper_and_complete_skill_payload(installed):
    workspace = installed.workspace
    path, saved = state(workspace)
    helper = path.parent / "config-install.py"
    bound = snapshot.verify(path.parent)
    assert saved["snapshot"] == str(bound)
    assert helper.read_text() == entry_text("slopmeister.session.verify", bound)
    assert hashlib.sha256(helper.read_bytes()).hexdigest() == saved["helper_sha256"]
    for tool, native in (("claude", ".claude"), ("codex", ".agents")):
        source = ROOT / f"dist/{tool}/targets/example-app/skills"
        for file in source.rglob("*"):
            if file.is_file():
                relative = f"{native}/skills/{file.relative_to(source)}"
                delivered = workspace / relative
                program = snapshot.program(relative)
                expected = entry_text(program, bound).encode() if program else file.read_bytes()
                assert delivered.read_bytes() == expected, relative


def test_native_settings_and_remaining_helpers_are_snapshotted(installed):
    workspace = installed.workspace
    access = json.loads((workspace / ".claude/access-settings.json").read_text())
    project = json.loads((workspace / ".claude/settings.json").read_text())
    # The contract is rendered into dist, which is what the installer delivers.
    source = json.loads((ROOT / "dist/claude/settings.json").read_text())
    assert access["hooks"] == source["hooks"]
    # Bug: a plain resume loads only the project settings and runs on without the access hooks.
    stop = f"{shlex.quote(str(ROOT / 'bin/slopmeister'))} account-resume stop"
    assert project["hooks"] == {
        "SessionStart": [
            {"matcher": "resume", "hooks": [{"type": "command", "command": stop, "timeout": 60}]}
        ]
    }
    restore = [
        hook["command"]
        for group in access["hooks"]["SessionStart"]
        if group.get("matcher") == "compact"
        for hook in group["hooks"]
    ]
    assert restore == ["~/.claude/notes-after-compaction.sh"], "compaction drops the task notes"
    # Bug: a registered hook names a script the home install never delivers, so it never runs.
    groups = [group for groups in source["hooks"].values() for group in groups]
    hooks = {
        hook["command"].removeprefix("exec ").split()[0]
        for group in groups
        for hook in group["hooks"]
    }
    delivered = {
        f"~/{entry.destination}" for entry in manifest.COMMON if entry.flag == manifest.EXEC
    }
    assert hooks <= delivered
    # Both tools run the same permission notice hook.
    assert source["hooks"]["PermissionRequest"] == [codex_hooks.GROUP], "prompt reaches no one"
    # The plot is attended, so it carries no standing Night mode grant.
    owner = [*source["autoMode"]["allow"], PROOF_OWNER_EXCEPTION]
    assert access["autoMode"] == {**source["autoMode"], "allow": owner}
    config = tomllib.loads((workspace / ".codex/config.toml").read_text())
    assert config["project_doc_max_bytes"] == 65536
    global_bytes = (ROOT / "plots/home/global.md").stat().st_size
    assert (workspace / "AGENTS.md").stat().st_size + global_bytes < config["project_doc_max_bytes"]


def test_tampered_native_rule_is_refused_and_exact_restoration_recovers(installed):
    rule = installed.workspace / ".codex/rules/permissions.rules"
    original = rule.read_bytes()
    rule.write_bytes(original + b"\n# tamper\n")
    result = install(installed.env, "--check", "example-app", str(installed.workspace), ok=False)
    assert "saved session configuration" in result.stderr
    rule.write_bytes(original)
    install(installed.env, "--check", "example-app", str(installed.workspace))


def test_product_source_changes_do_not_change_delivered_snapshot(installed):
    agreement = installed.workspace / "AGENTS.md"
    helper = installed.workspace / ".agents/skills/sow/SKILL.md"
    agreement_before, helper_before = agreement.read_bytes(), helper.read_bytes()
    assert agreement_before.startswith(
        (ROOT / "dist/codex/plots/example-app.md").read_bytes().rstrip()
    )
    assert helper_before == (ROOT / "dist/codex/skills/sow/SKILL.md").read_bytes()
    install(installed.env, "--check", "example-app", str(installed.workspace))
    assert agreement.read_bytes() == agreement_before and helper.read_bytes() == helper_before


def test_allow_leaves_raw_push_to_the_agent(installed):
    """Bug: shipping allow still asks before a raw push, a force push of the own branch too."""
    workspace = installed.workspace
    access = json.loads((workspace / ".claude/access-settings.json").read_text())
    asks = [rule for rule in access["permissions"].get("ask", []) if rule.startswith("Bash(git ")]
    rules = (workspace / ".codex/rules/git-permission.rules").read_text()
    assert asks == []
    assert '"push"' not in rules and 'decision="prompt"' not in rules
    helpers = [
        workspace / native / "skills/deliver/scripts/deliver.py"
        for native in (".agents", ".claude")
    ]
    ship = [line for line in rules.splitlines() if "skills/deliver/scripts/deliver.py" in line]
    assert ship == [
        f"prefix_rule(pattern={json.dumps(['python3', str(path)])}, "
        f'decision="allow", justification={json.dumps(SHIP_ALLOW)})'
        for path in helpers
    ]
    settings = access["permissions"]
    assert [f"Bash(python3 {path} *)" for path in helpers] == [
        rule for rule in settings["allow"] if "deliver.py" in rule
    ]
    assert not any("deliver.py" in rule for rule in settings.get("ask", []))
    config = (workspace / ".codex/config.toml").read_text()
    assert "approval_policy" not in config
    assert "approvals_reviewer" not in config


SERVER = {"sim": {"command": "npx", "args": ["-y", "example-mcp@1.0.0"]}}


def test_plot_tool_server_reaches_both_clients_only_for_its_plot(tmp_path, installed):
    """Bug: a declared plot server is lost under strict MCP, or a plot without one gains it."""
    server = '\n[target.mcp_servers.sim]\ncommand = "npx"\nargs = ["-y", "example-mcp@1.0.0"]\n'
    declaration = Path(installed.env["PLOT_DECLARATIONS"]) / "example-app/plot.toml"
    declaration.write_text(declaration.read_text() + server)
    env = installed.env
    workspace = worktree(installed.repo, "worker-server")
    install(env, "--prepare", "example-app", str(workspace))
    claude = json.loads((workspace / ".claude/plot-mcp.json").read_text())
    assert claude == {"mcpServers": SERVER}
    codex = tomllib.loads((workspace / ".codex/config.toml").read_text())["mcp_servers"]
    assert codex == SERVER
    other = worktree(installed.repo, "worker-other")
    install(env, "--prepare", "slopmeister", str(other))
    for plain in (installed.workspace, other):
        assert not (plain / ".claude/plot-mcp.json").exists()
        assert "mcp_servers" not in tomllib.loads((plain / ".codex/config.toml").read_text())


def test_deny_uses_native_one_command_git_approval(tmp_path):
    """Bug: deny either blocks the operator in Git hooks or gives the agent standing authority."""
    installed = prepared(tmp_path, "deny")
    workspace = installed.workspace
    access = json.loads((workspace / ".claude/access-settings.json").read_text())
    asks = access["permissions"]["ask"]
    rules = (workspace / ".codex/rules/git-permission.rules").read_text()
    for command in ("commit", "merge", "rebase", "cherry-pick", "revert", "am", "pull", "push"):
        assert f"Bash(git {command} *)" in asks
        assert f"Bash(git -C {workspace} {command} *)" in asks
        assert f'pattern=["git", "{command}"]' in rules
        assert f'pattern=["git", "-C", "{workspace}", "{command}"]' in rules
    claude_deliver = workspace / ".claude/skills/deliver/scripts/deliver.py"
    codex_deliver = workspace / ".agents/skills/deliver/scripts/deliver.py"
    assert f"Bash(python3 {claude_deliver} *)" in asks
    assert f'pattern=["python3", "{codex_deliver}"]' in rules
    assert 'decision="prompt"' in rules
    config = (workspace / ".codex/config.toml").read_text()
    assert "approval_policy" not in config
    assert "approvals_reviewer" not in config
    # Codex ignores and warns about a key under the sandbox table, the launcher owns approvals.
    sandbox = tomllib.loads(config)["sandbox_workspace_write"]
    assert set(sandbox) == {"writable_roots", "exclude_slash_tmp", "exclude_tmpdir_env_var"}
    for agreement in ("AGENTS.md", "CLAUDE.md"):
        text = (workspace / agreement).read_text()
        assert "no standing authority" in text
        assert "exact command once" in text


def test_shipping_deny_prompts_for_raw_push_and_fixed_ship(tmp_path):
    """Deny needs exact operator approval, not permanent refusal or standing authority."""
    installed = prepared(tmp_path, "allow", "deny")
    workspace = installed.workspace
    access = json.loads((workspace / ".claude/access-settings.json").read_text())
    asks = [rule for rule in access["permissions"]["ask"] if rule.startswith("Bash(git ")]
    rules = (workspace / ".codex/rules/git-permission.rules").read_text()
    assert asks == ["Bash(git push *)", f"Bash(git -C {workspace} push *)"]
    assert 'pattern=["git", "push"]' in rules
    assert 'pattern=["git", "commit"]' not in rules
    claude = json.loads((workspace / ".claude/access-settings.json").read_text())
    helper = workspace / ".claude/skills/deliver/scripts/deliver.py"
    assert f"Bash(python3 {helper} *)" in claude["permissions"]["ask"]
    codex_helper = workspace / ".agents/skills/deliver/scripts/deliver.py"
    assert f'pattern=["python3", "{codex_helper}"]' in rules
    config = (workspace / ".codex/config.toml").read_text()
    assert "approval_policy" not in config
    assert "approvals_reviewer" not in config
