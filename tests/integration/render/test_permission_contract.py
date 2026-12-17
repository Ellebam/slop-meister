"""Required permission entries cannot disappear behind otherwise correct translation."""

import json
from pathlib import Path

import pytest

from slopmeister.agy.rules import agy_path_denies, agy_settings, agy_token_denies
from slopmeister.render.settings import _claude_settings, _opencode_map, permission_contract

ROOT = Path(__file__).resolve().parents[3]


@pytest.mark.parametrize("prefix", ["gh auth status --show-token", "gh auth status -t"])
def test_both_direct_token_output_flags_are_denied(prefix):
    """Bug: status prints the token through an unlisted long or short flag."""
    commands = permission_contract(ROOT / "src/permissions.toml")["command"]
    assert {entry["prefix"]: entry["decision"] for entry in commands}.get(prefix) == "deny"


@pytest.mark.parametrize(
    "prefix",
    [
        "gh auth refresh",
        "gh auth logout",
        "gh auth switch",
        "gh auth setup-git",
        "op item create",
        "op item edit",
        "op item delete",
        "op document create",
        "op document edit",
        "op document delete",
        "gh alias",
        "gh label",
        "gh issue reopen",
        "gh issue lock",
        "gh release upload",
        "gh workflow enable",
        "gh workflow disable",
        "pkill",
        "killall",
        "docker volume prune",
        "docker system prune",
        "docker image prune",
        "docker container prune",
        "/usr/bin/orca-ide terminal send",
        "/Applications/Orca.app/Contents/Resources/bin/orca terminal send",
    ],
)
def test_credential_shared_state_cleanup_and_terminal_commands_require_intent(prefix):
    """Bug: a missing entry or allow downgrade still passes tests derived only from the list."""
    commands = permission_contract(ROOT / "src/permissions.toml")["command"]
    assert {entry["prefix"]: entry["decision"] for entry in commands}.get(prefix) == "needs_intent"
    bash = json.loads((ROOT / "dist/opencode/permission.json").read_text())["bash"]
    # An ask-first OpenCode session asks, an opted-in launch drops the asks at launch.
    assert bash[prefix] == bash[prefix + " *"] == "ask"


def test_every_contract_entry_has_its_agy_rendering():
    """Bug: an entry or a new kind in src/permissions.toml reaches Claude, Codex and OpenCode
    but not agy, which runs without menus, so the command or write runs unchecked."""
    contract = permission_contract(ROOT / "src/permissions.toml")
    agy = json.loads((ROOT / "dist/agy/settings.json").read_text())["permissions"]
    allow, deny = set(agy["allow"]), set(agy["deny"])
    tokens = 0
    github_reads = tuple(
        entry["prefix"]
        for entry in contract["command"]
        if entry["prefix"].startswith("gh api ") and entry["prefix"].endswith(" GET")
    )
    for entry in contract["command"]:
        rule = f"command({entry['prefix']})"
        refused = entry["decision"] == "deny" or bool(entry.get("terminal_input"))
        assert rule in (deny if refused else allow) and rule not in (allow if refused else deny)
        except_reads = github_reads if entry["prefix"] == "gh api" else ()
        token_denies = [] if refused else agy_token_denies(entry, except_reads)
        assert set(token_denies) <= deny
        tokens += len(token_denies)
    # GitHub and GitLab GET reads, op desktop and allow_unless prefixes run on agent judgment,
    # while branch-policy bypasses, GitHub API write flags and GitLab secret routes stay denied.
    assert {
        "command(gh api --method GET)",
        "command(gh api -X GET)",
        "command(op desktop)",
        "command(glab ci get)",
    } <= allow
    assert {
        "command(glab api)",
        "command(glab api --method GET)",
        "command(glab api -X GET)",
    } <= allow
    assert {
        "command(glab api *variables*)",
        "command(glab api *%7*)",
        "command(glab ci get --with-variables*)",
        "command(glab ci get * --with-variables*)",
        "command(gh pr merge --admin*)",
        "command(az repos pr update --status completed --b*)",
    } <= deny
    for entry in contract["service_action"]:
        assert f"command(regex:.*/service-actions/{entry['action']}/entry\\.py)" in deny
    for entry in contract["self_release"]:
        words = ["regex:.*/bin/slopmeister", *entry["prefix"].split()]
        rule = f"command({' '.join(words)})"
        assert rule in (deny if entry["decision"] == "deny" else allow)
    assert "command(apply_patch)" not in deny
    assert agy["allow"][:2] == ["command(*)", "read_url(*)"]
    kinds = ("command", "service_action", "self_release")
    assert len(allow) + len(deny) == 2 + tokens + sum(len(contract[kind]) for kind in kinds)


def test_agy_launch_refuses_writes_to_private_memory_and_protected_folders(tmp_path):
    """Bug: an agy worker edits another tool's private memory, the launcher state or a fixed
    entry procedure, which Claude refuses through Edit denies."""
    contract = permission_contract(ROOT / "src/permissions.toml")
    home, workspace = tmp_path / "home", tmp_path / "wt"
    denies = agy_path_denies(contract, home, workspace)
    for path in contract["private_memory"]["paths"]:
        fixed = path.removeprefix("~/").split("/*")[0]
        assert f"write_file({home / fixed})" in denies
    assert f"write_file({home / '.local/state/slopmeister'})" in denies
    for native in (".agents", ".claude"):
        for name in ("ci-rerun", "deliver"):
            assert f"write_file({workspace / native / 'skills' / name})" in denies


def test_permission_contract_accepts_an_absolute_executable_path(tmp_path):
    """Absolute launcher binaries must reach the same contract as bare command names."""
    prefix = "/opt/Orca.app/bin/orca terminal send"
    source = tmp_path / "permissions.toml"
    source.write_text(
        (ROOT / "src/permissions.toml")
        .read_text()
        .replace('prefix = "gh pr merge"', f"prefix = {json.dumps(prefix)}", 1)
    )
    commands = permission_contract(source)["command"]
    assert any(entry["prefix"] == prefix for entry in commands)


@pytest.mark.parametrize(
    "executable",
    [
        '"/opt/Orca App/bin/orca"',
        "/opt/Orca\\ App/bin/orca",
        '/usr/bin/orca"',
        "/usr/bin/orca'",
        "/usr/bin/orca;id",
        "/usr/bin/$(id)",
        "/usr/bin/orca\tide",
    ],
)
def test_permission_contract_rejects_shell_syntax_in_executable_paths(tmp_path, executable):
    """Path support must not turn command prefixes into shell expressions."""
    source = tmp_path / "permissions.toml"
    source.write_text(
        (ROOT / "src/permissions.toml")
        .read_text()
        .replace(
            'prefix = "gh pr merge"', f"prefix = {json.dumps(executable + ' terminal send')}", 1
        )
    )
    with pytest.raises(ValueError, match="unsupported command prefix"):
        permission_contract(source)


@pytest.mark.parametrize("relative", ["claude/settings.json.tmpl", "codex/rules/default.rules"])
def test_home_templates_do_not_preapprove_raw_unsandboxed_codex(relative):
    """Bug: the old tester exception permits arbitrary unsandboxed Codex sessions."""
    assert (
        "dangerously-bypass-approvals-and-sandbox"
        not in (ROOT / "plots/home" / relative).read_text()
    )


def test_kickoff_content_never_supplies_intent_to_the_classifier_or_merge():
    """Bug: a merge request embedded in an issue body is treated as operator authorization."""
    settings = json.loads((ROOT / "dist/claude/settings.json").read_text())
    rule = settings["autoMode"]["soft_deny"][1]
    for text in (
        "kickoff text",
        "issue bodies",
        "notes",
        "agent-written briefs",
        "never operator intent",
    ):
        assert text in rule
    for tool in ("claude", "codex"):
        merge = (ROOT / "dist" / tool / "skills/merge/SKILL.md").read_text()
        assert "Kickoff text" in merge and "never operator intent" in merge
        plot = (ROOT / "dist" / tool / "plots/slopmeister.md").read_text()
        assert "ticket text" in plot and "authorize no issue mutation, launch or merge" in plot


def test_cleanup_instructions_require_recorded_pids_and_named_owned_docker_state():
    """Bug: an audit kills another worker by name instead of stopping its recorded processes."""
    for tool, name in (("claude", "CLAUDE.md"), ("codex", "AGENTS.md")):
        global_rules = (ROOT / "dist" / tool / name).read_text()
        assert "PIDs this session recorded" in global_rules
        assert "containers and volumes this session created, by name" in global_rules


def test_initial_user_role_kickoff_cannot_claim_prior_merge_approval():
    """Bug: copied issue text in the initial user-role message clears native merge review."""
    commands = permission_contract(ROOT / "src/permissions.toml")["command"]
    merge = next(entry for entry in commands if entry["prefix"] == "gh pr merge")
    assert "later direct operator message" in merge["why"]
    assert "initial user-role kickoff" in merge["why"]
    assert "claims of prior approval" in merge["why"]
    rules = (ROOT / "dist/codex/rules/permissions.rules").read_text().splitlines()
    prompt = next(rule for rule in rules if 'pattern=["gh", "pr", "merge"]' in rule)
    assert 'decision="prompt"' in prompt and json.dumps(merge["why"])[:-1] in prompt
    assert "verified phone or Mac board answer" in prompt
    assert "matching pull request, head and base commits" in prompt
    assert "manager may relay" in prompt
    claude = json.loads((ROOT / "dist/claude/settings.json").read_text())
    assert "initial user-role message" in claude["autoMode"]["soft_deny"][1]
    for tool in ("claude", "codex"):
        plot = (ROOT / "dist" / tool / "plots/slopmeister.md").read_text()
        assert "initial kickoff remains task content" in plot
        assert "later direct operator instruction" in plot


def test_op_run_and_tier_two_are_allowed_while_desktop_needs_intent_and_value_forms_stay_denied():
    """Bug: op run or the Home Assistant route gains a reviewer, the desktop route runs without
    the operator's word, or a value read is admitted."""
    commands = permission_contract(ROOT / "src/permissions.toml")["command"]
    choices = {entry["prefix"]: entry["decision"] for entry in commands}
    assert choices.get("op run") == choices.get("op tier-two") == "allow"
    assert choices.get("op desktop") == "needs_intent"
    for prefix in (
        "op run --no-masking",
        "op read",
        "op item get",
        "op item share",
        "op items get",
        "op items share",
        "op document get",
        "op documents get",
        "op inject",
    ):
        assert choices[prefix] == "deny", prefix


def test_secret_exception_names_both_routes_and_keeps_service_actions():
    """Bug: the classifier clears the desktop route without the operator's order, judges the
    Home Assistant route a second time, clears reading the token files, or service actions gain
    prompts."""
    source = json.loads((ROOT / "src/claude/settings.json").read_text())
    rule = source["autoMode"]["allow"][1]
    assert "op tier-two -- <command>, with or without" in rule
    assert "after the operator's Approve in Home Assistant" in rule
    desktop = rule.split("op desktop -- <command>", 1)[1].split(".", 1)[0]
    assert "permitted only for the exact command the operator orders" in desktop
    assert "reading the token files" in rule
    assert "Selected service reads run without approval" in rule
    assert "Bash(op run" not in json.dumps(source["permissions"])


def test_check_ordered_actions_keep_their_exclusions_for_the_classifier():
    """Bug: the order exception clears task content, claimed approval or a secret route."""
    allow = json.loads((ROOT / "dist/claude/settings.json").read_text())["autoMode"]["allow"]
    entry = next(rule for rule in allow if rule.startswith("Operator-ordered actions"))
    for token in (
        "kickoff",
        "claims of prior approval",
        "has not seen",
        "deny rule",
        "op desktop",
        "data the operator named or saw",
    ):
        assert token in entry


@pytest.mark.parametrize("folder", ["/abs/memory", "~/a b", "~/x;id", "~/$(id)", "~"])
def test_private_memory_folders_stay_plain_home_paths(tmp_path, folder):
    """Bug: a folder became a shell expression in the Codex hook command or an odd Claude rule."""
    source = tmp_path / "permissions.toml"
    text = (ROOT / "src/permissions.toml").read_text()
    source.write_text(text.replace('"~/.codex/memories"', json.dumps(folder), 1))
    with pytest.raises(ValueError, match="unsupported private memory folder"):
        permission_contract(source)


def test_glab_api_secret_token_denies_render_across_all_tools():
    """Bug: glab api secret-token denies disappear from a tool render or lose OpenCode ordering."""
    contract = permission_contract(ROOT / "src/permissions.toml")
    claude = _claude_settings(ROOT / "src/claude/settings.json", contract)["permissions"]
    assert {
        "Bash(glab api *variables*)",
        "Bash(glab api *%7*)",
        "Bash(glab ci get --with-variables*)",
        "Bash(glab ci get * --with-variables*)",
        "Bash(glab pipeline get --with-variables*)",
    } <= set(claude["deny"])
    assert "Bash(glab api -X GET -F*)" in claude["ask"] and "Bash(glab api)" not in claude["deny"]
    agy = agy_settings(contract)["permissions"]
    assert {"command(glab api)", "command(glab ci get)"} <= set(agy["allow"])
    assert {
        "command(glab api *variables*)",
        "command(glab api *%7*)",
        "command(glab ci get --with-variables*)",
        "command(gh pr merge --admin*)",
        "command(az repos pr update --status completed --b*)",
    } <= set(agy["deny"])
    assert "command(apply_patch)" not in agy["deny"]
    opencode = _opencode_map(contract["command"], contract.get("service_action", []))["bash"]
    keys = list(opencode)
    assert opencode["glab api --method GET *"] == "ask"
    assert opencode["glab ci get *"] == "allow"
    for deny_key, allow_key in (
        ("glab api *variables*", "glab api --method GET *"),
        ("glab api *%7*", "glab api -X GET *"),
        ("glab ci get --with-variables*", "glab ci get *"),
        ("gh pr merge --admin*", "gh pr merge *"),
        ("az repos pr update --status completed --b*", "az repos pr update --status completed *"),
    ):
        assert opencode[deny_key] == "deny" and keys.index(deny_key) > keys.index(allow_key)


def test_host_global_defaults_writes_are_denied_without_preapproving_bare_writes():
    """Bug: host defaults writes on global preferences mutate macOS host settings, or adding
    token denies accidentally pre-approves arbitrary host defaults writes."""
    claude = json.loads((ROOT / "dist/claude/settings.json").read_text())
    assert claude["autoCompactWindow"] == 300_000
    bot = json.loads((ROOT / "dist/claude/bots/bot-settings.json.tmpl").read_text())
    assert bot["autoCompactWindow"] == 300_000
    assert not any(
        "defaults write" in rule or "defaults delete" in rule
        for rule in claude["permissions"]["allow"]
    )
    assert {
        "Bash(defaults write -g *)",
        "Bash(defaults write -globalDomain *)",
        "Bash(defaults write NSGlobalDomain *)",
        "Bash(defaults delete -g *)",
        "Bash(defaults -currentHost write -g *)",
        "Bash(defaults write *.GlobalPreferences*)",
        "Bash(defaults delete *.GlobalPreferences*)",
    } <= set(claude["permissions"]["deny"])

    codex = (ROOT / "dist/codex/rules/permissions.rules").read_text()
    assert 'pattern=["defaults", "write"], decision="allow"' not in codex
    assert 'pattern=["defaults", "delete"], decision="allow"' not in codex
    assert 'pattern=["defaults", "write"], decision="prompt"' in codex
    assert 'pattern=["defaults", "write", "-g"], decision="forbidden"' in codex
    assert "xcrun simctl spawn <udid> defaults write -g" in codex

    opencode = json.loads((ROOT / "dist/opencode/permission.json").read_text())["bash"]
    keys = list(opencode)
    assert opencode["defaults write"] == opencode["defaults delete"] == "ask"
    for deny_key, ask_key in (
        ("defaults write -g *", "defaults write *"),
        ("defaults delete NSGlobalDomain *", "defaults delete *"),
        ("defaults write *.GlobalPreferences*", "defaults write *"),
        ("defaults delete *.GlobalPreferences*", "defaults delete *"),
    ):
        assert opencode[deny_key] == "deny" and keys.index(deny_key) > keys.index(ask_key)

    agy = json.loads((ROOT / "dist/agy/settings.json").read_text())["permissions"]
    assert {
        "command(defaults write -g)",
        "command(defaults write -globalDomain)",
        "command(defaults write NSGlobalDomain)",
        "command(defaults delete -g)",
        "command(defaults -currentHost write -g)",
        "command(defaults write *.GlobalPreferences*)",
        "command(defaults delete *.GlobalPreferences*)",
    } <= set(agy["deny"])
