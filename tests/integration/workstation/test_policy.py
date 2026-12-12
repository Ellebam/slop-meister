"""Global restrictions preserve client settings and private approval data."""

import ast
import json
import os

import pytest

from slopmeister.render.settings import memory_denies, permission_contract
from tests.support.workstation import ROOT, machine, workstation


def _parsed_codex_rules(policy) -> dict[tuple[str, ...], str]:
    parsed: dict[tuple[str, ...], str] = {}
    for node in ast.parse(policy.read_text()).body:
        assert isinstance(node, ast.Expr) and isinstance(node.value, ast.Call)
        fields = {field.arg: ast.literal_eval(field.value) for field in node.value.keywords}
        parsed[tuple(fields["pattern"])] = fields["decision"]
    return parsed


@pytest.mark.parametrize("platform", ["darwin", "linux"])
def test_central_policy_installs_restrictions_without_session_allows(tmp_path, platform):
    home, bin_dir = machine(tmp_path)
    settings = home / ".claude/settings.json"
    settings.parent.mkdir()
    original = {
        "autoMemoryEnabled": True,
        "permissions": {
            "allow": ["Bash(personal-approval *)"],
            "deny": ["Read(~/.ssh/**)", "WebFetch", "Bash(personal-denial *)"],
        },
        "autoMode": {"allow": ["personal classifier rule"]},
        "private_setting": "do-not-print",
    }
    settings.write_text(json.dumps(original))
    saved = home / ".codex/rules/default.rules"
    saved.parent.mkdir(parents=True)
    saved.write_text('prefix_rule(pattern=["personal-approval"], decision="allow")\n')
    before = saved.read_bytes()
    result = workstation(
        home, bin_dir, "install", "--all", via_subprocess=True, SLOPMEISTER_PLATFORM=platform
    )
    assert result.returncode == 0, result.stderr
    policy = home / ".codex/rules/permissions.rules"
    assert policy.is_file(), "The ordinary installer omitted the central global policy"
    parsed = _parsed_codex_rules(policy)
    expected = {
        tuple(entry["prefix"].split()): "forbidden"
        for entry in permission_contract(ROOT / "src/permissions.toml")["command"]
        if entry["decision"] == "deny"
    }
    assert parsed == expected and set(parsed.values()) == {"forbidden"}
    current = json.loads(settings.read_text())
    generated = json.loads((ROOT / "dist/claude/settings.json").read_text())
    assert current["permissions"] == {
        "allow": original["permissions"]["allow"],
        "deny": [
            *original["permissions"]["deny"],
            *[rule for rule in generated["permissions"]["deny"] if rule.startswith("Bash(")],
            *memory_denies(permission_contract(ROOT / "src/permissions.toml")),
        ],
    }
    assert current["autoMode"] == {
        "allow": original["autoMode"]["allow"],
        "soft_deny": generated["autoMode"]["soft_deny"],
    }
    assert current["private_setting"] == "do-not-print" and current["autoMemoryEnabled"] is False
    assert (
        "skipDangerousModePermissionPrompt" not in current
        and "defaultMode" not in current["permissions"]
    )
    assert saved.read_bytes() == before
    assert "do-not-print" not in result.stdout + result.stderr
    assert "personal-approval" not in result.stdout + result.stderr


def test_policy_diff_never_echoes_live_content(tmp_path):
    home, bin_dir = machine(tmp_path)
    (home / ".claude").mkdir()
    (home / ".claude/settings.json").write_text(
        '{"permissions":{"allow":["Bash(private-approval *)"]},"private":"do-not-print"}'
    )
    (home / ".codex/rules").mkdir(parents=True)
    (home / ".codex/rules/permissions.rules").write_text("private-owned-file-content")
    (home / ".codex/rules/default.rules").write_bytes(b"\xffprivate-saved-approval")
    (home / ".codex/config.toml").write_text(
        'model_context_window = 272000\napi_token = "unrelated-secret-value"\n'
    )
    run = workstation(home, bin_dir, "diff", via_subprocess=True)
    assert run.returncode == 0
    for marker in ("private-", "do-not-print", "unrelated-secret-value"):
        assert marker not in run.stdout + run.stderr
    assert "differs: .codex/config.toml model_context_window" in run.stdout
    assert "differs: .claude/settings.json central restrictions" in run.stdout
    assert "differs: .codex/rules/permissions.rules central restrictions" in run.stdout


@pytest.mark.parametrize(
    "original",
    [
        b'{"private":"do-not-print",',
        b'{"permissions":5}',
        b'{"permissions":{"deny":"private-denial"}}',
        b'{"autoMode":{"soft_deny":"private-denial"}}',
        b'{"autoMode":{"soft_deny":[5]}}',
    ],
)
def test_invalid_policy_preflight_preserves_every_home_entry(tmp_path, original):
    home, bin_dir = machine(tmp_path)
    path = home / ".claude/settings.json"
    path.parent.mkdir()
    path.write_bytes(original)
    result = workstation(home, bin_dir, "install", "--all", via_subprocess=True)
    assert result.returncode == 1 and "nothing written" in result.stderr
    assert path.read_bytes() == original
    assert not (home / ".claude/CLAUDE.md").exists()
    assert not (home / ".codex").exists()
    assert not (home / ".slopmeister-backup").exists()
    assert "do-not-print" not in result.stdout + result.stderr


@pytest.mark.parametrize("kind", ["symlink", "directory", "fifo"])
@pytest.mark.parametrize("name", [".claude/settings.json", ".codex/config.toml"])
def test_unsafe_policy_target_is_refused_without_following_or_blocking(tmp_path, kind, name):
    home, bin_dir = machine(tmp_path)
    path = home / name
    path.parent.mkdir()
    target = tmp_path / "untouched.json"
    target.write_text('{"private":"unchanged"}')
    if kind == "symlink":
        path.symlink_to(target)
    elif kind == "directory":
        path.mkdir()
    else:
        os.mkfifo(path)
    result = workstation(home, bin_dir, "install", name)
    assert result.returncode == 1 and "unsafe" in result.stderr
    assert target.read_text() == '{"private":"unchanged"}'
    assert not (home / ".slopmeister-backup").exists()


def test_named_policy_install_repairs_owned_decisions_and_leaves_other_entries(tmp_path):
    home, bin_dir = machine(tmp_path)
    policy = home / ".codex/rules/permissions.rules"
    policy.parent.mkdir(parents=True)
    original = b'prefix_rule(pattern=["op","read"],decision="allow")\n'
    policy.write_bytes(original)
    result = workstation(home, bin_dir, "install", ".codex/rules/permissions.rules")
    assert result.returncode == 0
    assert 'pattern=["op", "read"], decision="forbidden"' in policy.read_text()
    backups = list((home / ".slopmeister-backup").glob("*/.codex/rules/permissions.rules"))
    assert [path.read_bytes() for path in backups] == [original]
    assert not (home / ".claude").exists()
    assert not (home / ".codex/AGENTS.md").exists()


def test_policy_install_does_not_overwrite_a_concurrent_client_edit(tmp_path, monkeypatch):
    from slopmeister.errors import SlopmeisterError
    from slopmeister.workstation import rules

    home = tmp_path / "home"
    path = home / rules.CLAUDE_LIVE
    path.parent.mkdir(parents=True)
    original = b'{"private":"initial"}'
    changed = b'{"private":"client edit"}'
    path.write_bytes(original)
    backup = rules._backup

    def concurrent_edit(backups, name, content):
        backup(backups, name, content)
        path.write_bytes(changed)

    monkeypatch.setattr(rules, "_backup", concurrent_edit)
    with pytest.raises(SlopmeisterError, match="changed during install"):
        rules.install(home, tmp_path / "backups", rules.CLAUDE_LIVE)
    assert path.read_bytes() == changed
    assert (tmp_path / "backups" / rules.CLAUDE_LIVE).read_bytes() == original
    assert sorted(p.name for p in path.parent.iterdir()) == ["settings.json"]


def test_central_policy_backups_and_repeat_install_preserve_new_saved_approvals(tmp_path):
    home, bin_dir = machine(tmp_path)
    settings = home / ".claude/settings.json"
    settings.parent.mkdir()
    original = b'{"private":"do-not-print"}'
    settings.write_bytes(original)
    saved = home / ".codex/rules/default.rules"
    saved.parent.mkdir(parents=True)
    saved.write_text('prefix_rule(pattern=["personal-approval"],decision="allow")\n')
    result = workstation(
        home, bin_dir, "install", ".claude/settings.json", ".codex/rules/permissions.rules"
    )
    assert result.returncode == 0
    backups = list((home / ".slopmeister-backup").glob("*/.claude/settings.json"))
    assert [path.read_bytes() for path in backups] == [original]
    assert all(
        path.stat().st_mode & 0o777 == 0o600 and path.parent.stat().st_mode & 0o777 == 0o700
        for path in backups
    )
    saved.write_bytes(
        saved.read_bytes() + b'prefix_rule(pattern=["later-approval"],decision="allow")\n'
    )
    snapshot = {
        path: path.stat().st_mtime_ns
        for path in (settings, home / ".codex/rules/permissions.rules", saved)
    }
    repeat = workstation(
        home, bin_dir, "install", ".claude/settings.json", ".codex/rules/permissions.rules"
    )
    assert repeat.returncode == 0 and "Everything already up to date" in repeat.stdout
    assert {path: path.stat().st_mtime_ns for path in snapshot} == snapshot


def test_custom_soft_denials_survive_without_duplicate_central_entries(tmp_path):
    home, bin_dir = machine(tmp_path)
    settings = home / ".claude/settings.json"
    settings.parent.mkdir()
    central = json.loads((ROOT / "dist/claude/settings.json").read_text())["autoMode"]["soft_deny"]
    previous = [
        central[0],
        "private-soft-rule-one",
        "private-soft-rule-two",
        "private-soft-rule-one",
    ]
    settings.write_text(json.dumps({"autoMode": {"soft_deny": previous}}))
    first = workstation(home, bin_dir, "install", ".claude/settings.json", via_subprocess=True)
    assert first.returncode == 0, first.stderr
    current = json.loads(settings.read_text())["autoMode"]["soft_deny"]
    assert current[: len(previous)] == previous
    assert all(rule in current for rule in central)
    assert all(current.count(rule) == 1 for rule in central if rule not in previous)
    before = settings.stat().st_mtime_ns
    repeat = workstation(home, bin_dir, "install", ".claude/settings.json", via_subprocess=True)
    assert repeat.returncode == 0 and "Everything already up to date" in repeat.stdout
    assert settings.stat().st_mtime_ns == before
    assert "private-soft-rule" not in first.stdout + first.stderr + repeat.stdout + repeat.stderr


def test_missing_central_soft_rule_diffs_beside_custom_rules(tmp_path):
    """Bug: a missing soft rule never returns, a custom one goes or $defaults drops."""
    key = "soft_deny"
    home, bin_dir = machine(tmp_path)
    settings = home / ".claude/settings.json"
    settings.parent.mkdir()
    generated = json.loads((ROOT / "dist/claude/settings.json").read_text())
    mode = {"soft_deny": generated["autoMode"]["soft_deny"]}
    current = {
        "permissions": {
            "deny": [r for r in generated["permissions"]["deny"] if r.startswith("Bash(")]
        },
        "autoMode": {**mode, key: [*mode[key][:-1], "private-soft-rule"]},
    }
    assert mode[key][0] == "$defaults"
    settings.write_text(json.dumps(current))
    before = workstation(home, bin_dir, "diff", via_subprocess=True)
    assert before.returncode == 0 and "differs: .claude/settings.json" in before.stdout
    repaired = workstation(home, bin_dir, "install", ".claude/settings.json", via_subprocess=True)
    assert repaired.returncode == 0
    after = workstation(home, bin_dir, "diff", via_subprocess=True)
    assert after.returncode == 0 and "unchanged: .claude/settings.json" in after.stdout
    assert json.loads(settings.read_text())["autoMode"][key] == [
        *mode[key][:-1],
        "private-soft-rule",
        mode[key][-1],
    ]
    assert "private-soft-rule" not in before.stdout + repaired.stdout + after.stdout


# A retired read text, exactly as an earlier render shipped it.
EARLIER_READ_TEXT = (
    "For requested repository and tracker inspection, prefer existing named gh and glab "
    "read commands when they provide the requested result. Write an API read as gh api or"
    " glab api with --method GET or -X GET directly after api and the query in the URL. A"
    " launched session runs that form by rule, also with --hostname or a raw field after "
    "the method. A second method option, a request body, a typed field, GraphQL and a "
    "listed credential endpoint, such as variables, tokens or secrets, ask the operator. "
    "Other gh api and glab api commands retain native review of the exact command. The "
    "task supplies authority for requested repository and tracker reads through the "
    "existing signed-in client, including a read requested in the kickoff. This is read "
    "authority, never write consent. Verify the known task destination and repository or "
    "tracker endpoint, a read-only method and no request body. GET alone does not "
    "establish a safe endpoint. Unrequested writes, changed methods, request bodies, "
    "GraphQL mutations, variable and credential endpoints, account changes and unknown "
    "destinations keep their operator-intent or deny rules. Do not change authentication "
    "or bypass native review."
)


def test_changed_central_soft_rule_replaces_its_earlier_text_and_keeps_custom_rules(tmp_path):
    """Bug: a home install keeps the superseded read text beside the new one, so the classifier
    still treats an explicit GET as allowed by rule."""
    home, bin_dir = machine(tmp_path)
    settings = home / ".claude/settings.json"
    settings.parent.mkdir()
    central = json.loads((ROOT / "dist/claude/settings.json").read_text())["autoMode"]["soft_deny"]
    # An operator rule that shares a Slopmeister text's opening words is still the operator's.
    lookalike = " ".join(central[2].split()[:8]) + " the operator's own rule."
    soft = [central[0], EARLIER_READ_TEXT, "private-soft-rule", lookalike]
    settings.write_text(json.dumps({"autoMode": {"soft_deny": soft}}))
    result = workstation(home, bin_dir, "install", ".claude/settings.json")
    assert result.returncode == 0, result.stderr
    current = json.loads(settings.read_text())["autoMode"]["soft_deny"]
    assert current == [central[0], "private-soft-rule", lookalike, *central[1:]]


def test_agy_global_settings_keep_operator_rules_and_repeat_without_writing(tmp_path):
    """Orca chats and bots start agy with no settings flag, so its global file carries the rules.
    An operator's own keys and rules stay, also a deny the rendered command(*) would allow."""
    from slopmeister.agy.rules import agy_home_denies, agy_path_denies

    home, bin_dir = machine(tmp_path)
    settings = home / ".gemini/antigravity-cli/settings.json"
    settings.parent.mkdir(parents=True)
    original = {
        "trustedWorkspaces": ["/operator/folder"],
        "toolPermission": "request-review",
        "enableTerminalSandbox": True,
        "useG1Credits": True,
        "permissions": {"allow": ["read_file(/operator)"], "deny": ["command(curl)"]},
    }
    settings.write_text(json.dumps(original))
    name = ".gemini/antigravity-cli/settings.json"
    assert workstation(home, bin_dir, "install", name).returncode == 0
    current = json.loads(settings.read_text())
    rendered = json.loads((ROOT / "dist/agy/settings.json").read_text())
    # agy drops its off defaults at start, so the install stores them as absent, which is off.
    off = {"enableTerminalSandbox", "useG1Credits"}
    assert (
        current["trustedWorkspaces"] == original["trustedWorkspaces"]
        and not off & set(current)
        and all(rendered[key] is False for key in off)
    ) and {key: current[key] for key in rendered if key not in off | {"permissions"}} == {
        key: value for key, value in rendered.items() if key not in off | {"permissions"}
    }
    allow, deny = current["permissions"]["allow"], current["permissions"]["deny"]
    assert (allow[0], deny[0]) == ("read_file(/operator)", "command(curl)")
    assert set(allow[1:]) == set(rendered["permissions"]["allow"]) and (
        "command(glab api *variables*)" in deny and "command(glab api)" not in deny
    )
    # Every managed deny lands exactly once, and a launched worker passes them all with
    # --settings, so precedence cannot loosen it.
    contract = permission_contract(ROOT / "src/permissions.toml")
    managed = rendered["permissions"]["deny"] + agy_home_denies(contract, home)
    launched = rendered["permissions"]["deny"] + agy_path_denies(contract, home, tmp_path)
    assert sorted(deny) == sorted(["command(curl)", *managed]) and set(managed) <= set(launched)
    # agy saves the file in its own layout and without its off defaults, which is no difference.
    settings.write_text(json.dumps(current, separators=(",", ":")))
    before = settings.stat().st_mtime_ns
    repeat = workstation(home, bin_dir, "install", name)
    assert repeat.returncode == 0 and f"unchanged: {name}" in repeat.stdout
    assert settings.stat().st_mtime_ns == before


def test_agy_install_retires_dropped_denies(tmp_path):
    """Bug: the install only added rules, so retired denies stayed beside the new allows on
    existing hosts and the guard still refused routine GitHub/GitLab API reads and op desktop."""
    from slopmeister.session import agy_guard

    home, bin_dir = machine(tmp_path)
    settings = home / ".gemini/antigravity-cli/settings.json"
    settings.parent.mkdir(parents=True)
    retired = [
        "command(gh api --method GET)",
        "command(gh api -X GET)",
        "command(glab api)",
        "command(glab api --method GET)",
        "command(glab api -X GET)",
        "command(op desktop)",
        "command(apply_patch)",
    ]
    # An operator deny that only starts with a retired text is the operator's own.
    lookalike = "command(gh api --method GET repos/private)"
    deny = ["command(curl)", *retired, lookalike]
    settings.write_text(json.dumps({"permissions": {"deny": deny}}))
    name = ".gemini/antigravity-cli/settings.json"
    assert workstation(home, bin_dir, "install", name).returncode == 0
    permissions = json.loads(settings.read_text())["permissions"]
    assert permissions["deny"][:2] == ["command(curl)", lookalike]
    assert not set(retired) & set(permissions["deny"])
    assert {"command(glab api)", "command(op desktop)", "command(gh api --method GET)"} <= set(
        permissions["allow"]
    )

    def decide(line):
        return agy_guard.decision({"toolCall": {"args": {"CommandLine": line}}}, str(home))

    assert decide("glab api --method GET projects/1/pipelines") == {"decision": "allow"}
    assert decide("glab ci get -p 123") == {"decision": "allow"}
    assert decide("op desktop -- env") == {"decision": "allow"}
    assert decide("gh pr merge 1 --admin")["decision"] == "deny"
    assert decide("glab ci get --with-variables")["decision"] == "deny"
    assert decide("glab api projects/1/variables") == {
        "decision": "deny",
        "reason": agy_guard.REASON.format("command(glab api *variables*)"),
    }
