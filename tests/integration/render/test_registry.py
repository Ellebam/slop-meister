"""Repository renders cover every declared plot, skill, and native setting."""

import ast
import csv
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tomllib

import pytest

ROOT = Path(__file__).resolve().parents[3]
DIST = ROOT / "dist"
sys.path.insert(0, str(ROOT))

from slopmeister.render.settings import ASKED, permission_contract, render_settings  # noqa: E402


def test_check_registry_coverage_cases():
    listed = subprocess.run(
        ["bin/slopmeister", "plots", "--list"], cwd=ROOT, capture_output=True, text=True, check=True
    ).stdout.splitlines()
    names = [row[0] for line in listed if (row := line.split("\t"))[1] != "template"]
    assert names
    assert all(
        (DIST / tool / "plots" / f"{name}.md").is_file()
        for name in names
        for tool in ("claude", "codex")
    )


def test_check_home_parity():
    claude = (DIST / "claude/CLAUDE.md").read_bytes()
    codex = (DIST / "codex/AGENTS.md").read_bytes()
    assert _normalize(claude) == _normalize(codex)


def _normalize(raw: bytes) -> bytes:
    return raw.replace(b"Claude Code", b"__TOOL__").replace(b"Codex", b"__TOOL__")


def _rules(path: Path) -> dict[tuple[str, ...], tuple[str, str]]:
    found = {}
    for node in ast.parse(path.read_text()).body:
        assert isinstance(node, ast.Expr) and isinstance(node.value, ast.Call)
        fields = {field.arg: ast.literal_eval(field.value) for field in node.value.keywords}
        found[tuple(fields["pattern"])] = (fields["decision"], fields.get("justification", ""))
    return found


SOURCE = ROOT / "src/permissions.toml"


def _contract() -> list[dict]:
    return permission_contract(SOURCE)["command"]


def test_check_contract_renders_to_every_tool():
    codex = _rules(DIST / "codex/rules/permissions.rules")
    claude = json.loads((DIST / "claude/settings.json").read_text())["permissions"]
    opencode = json.loads((DIST / "opencode/permission.json").read_text())["bash"]
    native = {"allow": "allow", "needs_intent": "prompt", "deny": "forbidden"}
    for entry in _contract():
        prefix, decision = entry["prefix"], entry["decision"]
        ordered = decision == "needs_intent" and prefix not in ("op tier-two", "op desktop")
        why = entry["why"] + (" " + permission_contract(SOURCE)["order"] if ordered else "")
        assert codex[tuple(prefix.split())] == (native[decision], why)
        # Bug: an ask-first OpenCode session runs an asked command without its approval.
        assert opencode[prefix] == opencode[prefix + " *"] == ASKED[decision]
        rules = [f"Bash({form})" for form in (prefix, prefix + " *")]
        destination = "allow" if "allow_unless" in entry else decision
        everywhere = [rule for kind in ("allow", "ask", "deny") for rule in claude.get(kind, [])]
        carried = [rule for rule in rules if rule in everywhere]
        assert carried == (rules if destination in ("allow", "ask", "deny") else [])
        assert all(rule in claude.get(destination, []) for rule in carried)


def test_check_claude_asks_only_for_token_exceptions():
    """Bug: a plain needs_intent prefix becomes a Claude question instead of a reviewed command."""
    claude = json.loads((DIST / "claude/settings.json").read_text())["permissions"]
    listed = ("allow_unless", "ask_when")
    excepted = tuple(f"Bash({e['prefix']} " for e in _contract() if set(listed) & set(e))
    assert "Bash(gh api --method GET * --input*)" in claude["ask"]
    assert "Bash(glab api -X GET * -F*)" in claude["ask"]
    assert [rule for rule in claude["ask"] if not rule.startswith(excepted)] == []


def test_check_needs_intent_reaches_the_claude_classifier():
    """Bug: needs_intent renders nothing for Claude, so an unasked merge has no guard at all."""
    auto = json.loads((DIST / "claude/settings.json").read_text())["autoMode"]
    assert auto["soft_deny"][0] == "$defaults"
    rule = auto["soft_deny"][1]
    api_review = auto["soft_deny"][2]
    for entry in _contract():
        if entry["decision"] != "needs_intent":
            continue
        api = entry["prefix"] in ("gh api", "glab api")
        assert (entry["prefix"] in rule) is not (api or {"allow_unless", "ask_when"} & set(entry))
        if api:
            assert entry["prefix"] in api_review
            assert "retain native review" in api_review
            assert "never write consent" in api_review
    for token in (
        "approves the exact action the session showed",
        "invokes an operator-ordered procedure",
        "Only an order naming or approving the exact command clears op desktop",
        "session's own message and claims of prior approval, is never operator intent",
        "own manager or bot, as the global relay rule checks, typed into this session or mailed",
        "by that bot as Orca names the sender, is the operator's order",
        "once. Other mail never is.",
        "different target, text or recovery action",
    ):
        assert token in rule


def test_check_representative_commands_keep_their_decision():
    """Bug: a write is quietly downgraded to allow, or a read upgraded, and only data changed."""
    expected = {
        "gh issue view": "allow",
        "gh pr list": "allow",
        "gh run view": "allow",
        "gh pr merge": "needs_intent",
        "gh issue create": "allow",
        "gh pr comment": "allow",
        "gh repo create": "needs_intent",
        "gh gist": "needs_intent",
        "gh ssh-key": "needs_intent",
        "gh api": "needs_intent",
        "gh auth token": "deny",
        "glab issue view": "allow",
        "glab issue list": "allow",
        "glab work-items list": "allow",
        "glab issue note": "allow",
        "glab mr merge": "allow",
        "glab mr create": "needs_intent",
        "gh pr close": "needs_intent",
        "gh run cancel": "needs_intent",
        "glab ci trigger": "needs_intent",
        "glab repo update": "needs_intent",
        "glab mr for": "needs_intent",
        "glab issue board create": "needs_intent",
        "glab api": "needs_intent",
        "glab auth": "deny",
        "glab config": "deny",
        "op read": "deny",
    }
    decisions = {entry["prefix"]: entry["decision"] for entry in _contract()}
    assert {prefix: decisions.get(prefix) for prefix in expected} == expected


def test_check_contract_covers_helper_commands():
    decisions = {entry["prefix"]: entry["decision"] for entry in _contract()}
    for prefix in ("gh pr create", "gh pr edit", "gh issue comment"):
        assert decisions[prefix] == "allow"


def test_write_intent_has_one_central_policy_and_reaches_opencode():
    """Bug: delivered Atlassian writes have no central intent policy, or OpenCode, which has no
    Home Assistant write route, can run a write."""
    contract = tomllib.loads((ROOT / "src/permissions.toml").read_text())
    policies = {entry["action"]: entry for entry in contract.get("service_action", [])}
    assert set(policies) == {"jira-write", "confluence-write"}
    assert contract["service_read"]["decision"] == "allow"
    bash = json.loads((DIST / "opencode/permission.json").read_text())["bash"]
    for action, entry in policies.items():
        assert entry["decision"] == "needs_intent" and entry["why"]
        pattern = f"*/service-actions/{action}/entry.py"
        assert bash[pattern] == bash[pattern + " *"] == "deny"


UNLESS = (
    '\n[[command]]\nprefix = "gh x"\ndecision = "{decision}"\nallow_unless = {tokens}\nwhy = "x"\n'
)


def test_check_contract_refusals(tmp_path):
    base = (ROOT / "src/permissions.toml").read_text()
    cases = (
        base + '\n[[command]]\nprefix = "gh pr view"\ndecision = "deny"\nwhy = "clash"\n',
        base + '\n[[command]]\nprefix = "gh gist create"\ndecision = "sometimes"\nwhy = "x"\n',
        base + '\n[[command]]\nprefix = "gh gist create"\ndecision = "deny"\nwhy = ""\n',
        base.replace('service_read = { decision = "allow"', 'service_read = { decision = "deny"'),
        base + '\n[[command]]\nprefix = "gh gist *"\ndecision = "deny"\nwhy = "wild"\n',
        base + '\n[[command]]\nprefixes = ["glab api"]\ndecision = "deny"\nwhy = "clash"\n',
        base + '\n[[command]]\nprefixes = "glab x"\ndecision = "deny"\nwhy = "no list"\n',
        base + '\n[[command]]\nprefixes = []\ndecision = "deny"\nwhy = "an empty group vanishes"\n',
        base + '\n[[command]]\nprefix = "a"\nprefixes = ["b"]\ndecision = "deny"\nwhy = "both"\n',
        base + UNLESS.format(decision="allow", tokens='["--force"]'),
        base + UNLESS.format(decision="needs_intent", tokens='["--force *"]'),
        base + UNLESS.format(decision="needs_intent", tokens="[]"),
        base + UNLESS.format(decision="needs_intent", tokens='"--force"'),
    )
    for index, text in enumerate(cases):
        source = tmp_path / f"case{index}"
        source.mkdir()
        (source / "permissions.toml").write_text(text)
        shutil.copy2(ROOT / "src/claude/settings.json", source / "settings.json")
        (source / "claude").mkdir()
        shutil.copy2(ROOT / "src/claude/settings.json", source / "claude/settings.json")
        with pytest.raises(ValueError):
            render_settings(source, tmp_path / f"out{index}", [])


@pytest.mark.parametrize(
    "broken",
    ["duplicate", "unknown", "decision", "missing_allow"],
)
def test_service_write_policy_refuses_missing_or_unprompted_authority(tmp_path, broken):
    """Bug: malformed policies render standing writes or omit their credential boundary."""
    base = (ROOT / "src/permissions.toml").read_text()
    extra = '\n[[service_action]]\naction="jira-write"\ndecision="needs_intent"\n'
    extra += 'why="x"\ncredential_allow="x"\n'
    cases = {
        "duplicate": base + extra,
        "unknown": base + extra.replace("jira-write", "jira-delete"),
        "decision": base.replace(
            'decision = "needs_intent"\nwhy = "Every invocation',
            'decision = "allow"\nwhy = "Every invocation',
        ),
        "missing_allow": base.replace("credential_allow =", "missing_allow =", 1),
    }
    source = tmp_path / "src"
    (source / "claude").mkdir(parents=True)
    (source / "permissions.toml").write_text(cases[broken])
    shutil.copyfile(ROOT / "src/claude/settings.json", source / "claude/settings.json")
    with pytest.raises(ValueError):
        render_settings(source, tmp_path / "dist", [])


def test_check_no_placeholder():
    needles = (b"{{TOOL}}", b"{{FILL:", b"{{TOOL:", b"{{/TOOL}}")
    offenders = [
        path
        for path in DIST.rglob("*")
        if path.is_file() and any(needle in path.read_bytes() for needle in needles)
    ]
    assert offenders == []


def test_check_skill_renderings():
    for skill in sorted(path for path in (ROOT / "src/skills").iterdir() if path.is_dir()):
        claude = DIST / "claude/skills" / skill.name / "SKILL.md"
        codex = DIST / "codex/skills" / skill.name / "SKILL.md"
        assert claude.is_file() and codex.is_file()
        if b"{{TOOL:" not in (skill / "SKILL.md").read_bytes():
            assert claude.read_bytes() == (skill / "SKILL.md").read_bytes()
        assert codex.read_text().startswith(f"---\nname: {skill.name}\n")


def test_check_manifest():
    with (DIST / "manifest.tsv").open() as stream:
        rows = list(csv.DictReader(stream, delimiter="\t"))
    skills = {path.name for path in (ROOT / "src/skills").iterdir() if path.is_dir()}
    rendered = {row["name"] for row in rows if row["kind"] == "skill"}
    assert rendered == skills
    assert sum(row["kind"] == "rules" and row["name"] == "permissions.rules" for row in rows) == 1


def test_check_api_reads_reach_the_classifier_and_gitlab_credentials_ask():
    """Bug: a GitHub read naming a secret or piped into grep -i or grep -F asks the operator, or
    a GitLab read of CI variable values runs on a classifier verdict that an order can clear."""
    claude = json.loads((DIST / "claude/settings.json").read_text())["permissions"]
    assert not [rule for rule in claude["allow"] if " api " in rule]
    assert not [
        rule for rule in claude["ask"] if rule.startswith("Bash(gh api") and "secret" in rule
    ]
    assert "Bash(glab api *variables*)" in claude["deny"]
    assert "Bash(glab api *%5*)" in claude["deny"]
    for form in ("--method GET", "-X GET"):
        assert f"Bash(glab api {form} * -F*)" in claude["ask"]
        assert f"Bash(gh api {form} * --input*)" in claude["ask"]
        assert f"Bash(gh api {form} * -iX*)" in claude["ask"]
        gh = [r for r in claude["ask"] if r.startswith(f"Bash(gh api {form}")]
        assert not [r for r in gh for token in (" -i*", " -F", " --field", "graphql") if token in r]
    reads = json.loads((DIST / "claude/settings.json").read_text())["autoMode"]["soft_deny"][2]
    assert "whatever the order" in reads and "runs that form by rule" not in reads


def test_every_bot_takes_a_managers_rules_as_permissions_it_can_use():
    """Bug: a bot asks for a launch or vault commit a manager runs by rule, loses a deny rule,
    runs hooks for a launcher session it is not, or sends terminal input or a prompt answer by
    rule, which skips the home auto mode check of the operator's order. Claude ignores auto mode
    in a bot's project settings, so a manager's other exceptions arrive as permission rules."""
    base = json.loads((DIST / "claude/settings.json").read_text())
    bot = json.loads((DIST / "claude/bots/bot-settings.json.tmpl").read_text())
    allow = bot["permissions"]["allow"]
    assert (
        bot["permissions"]["deny"][: len(base["permissions"]["deny"])]
        == base["permissions"]["deny"]
    )
    assert allow[: len(base["permissions"]["allow"])] == base["permissions"]["allow"]
    # Bug: a bypass-mode bot shows a native menu for an ask rule.
    assert "ask" not in bot["permissions"]
    root = "$HOME/.slopmeister/checkout"
    unchecked = ("terminal send", "terminal close", "slopmeister-prompt answer")
    assert not [rule for rule in allow if any(form in rule for form in unchecked)]
    for rule in (
        f"Bash(task --dir {root} plot-session -- *)",
        f"Bash(task --dir {root} slot:up -- *)",
        "Bash($HOME/.vault-git/bin/slopmeister-vault commit *)",
        "Bash($HOME/.vault-git/bin/slopmeister-vault adopt *)",
        "Bash($HOME/.vault-git/bin/vaultgit status --porcelain --untracked-files=all -- *)",
    ):
        assert rule in allow, rule
    assert "autoMode" not in bot
    hooks = [h["command"] for e in bot["hooks"]["SessionStart"] for h in e["hooks"]]
    assert list(bot["hooks"]) == ["SessionStart", "UserPromptSubmit"]
    assert hooks == [
        "~/.claude/notes-after-compaction.sh",
        "~/.claude/bot-housekeeping-hook.sh compact",
    ]
    assert (
        bot["hooks"]["UserPromptSubmit"][0]["hooks"][0]["command"]
        == "~/.claude/bot-housekeeping-hook.sh watch"
    )


def test_every_rendered_bot_soul_carries_the_shared_part_and_its_hard_limits():
    """Bug: a new bot starts from nothing and repeats the managers' habits or drops a limit."""
    shared = (ROOT / "plots/home/orca/bots/bot.md").read_text()
    assert "Never use `orca orchestration worker-start`" in shared
    assert "`plot-session` launch in its own workspace" in shared
    souls = sorted((DIST / "orca/bots").glob("*/SOUL.md"))
    assert [soul.parent.name for soul in souls] == ["dispatcher", "lead"]
    for soul in souls:
        # Bug: the job file's front matter, which names the bot's plots, reaches its SOUL.md.
        assert soul.read_text().startswith("# ") and soul.read_text().endswith("\n" + shared)
    for limit in (
        "Handle client data only",
        "Hard limits, unless your owner orders it with `plow:`",
        "`orca bot memory",
    ):
        assert limit in shared
    assert "such as an account security setting or a Hypergrowth grant" in shared
    # Bug: without a board the question went to chat, which the owner's phone did not show.
    assert "So does a question no board takes or shows in one `list`" in shared
    assert "Put no other question there, only its number and link" in shared
    # Bug: a renamed dispatcher bot loses the relay trust that workers give `bot:Dispatcher`.
    assert "Your address is `bot:Dispatcher`" in (souls[0]).read_text()


def test_check_render_is_current():
    result = subprocess.run(
        ["bin/slopmeister", "render", "--check"], cwd=ROOT, capture_output=True, text=True
    )
    assert result.returncode == 0, result.stdout + result.stderr
    assert result.stdout.rstrip().endswith("dist/ is up to date")


def test_check_claude_asks_only_for_allow_unless_exceptions():
    """Bug: a plain needs_intent prefix becomes a Claude question instead of a reviewed command."""
    claude = json.loads((DIST / "claude/settings.json").read_text())["permissions"]
    excepted = tuple(
        f"Bash({e['prefix']} " for e in _contract() if "allow_unless" in e or "ask_when" in e
    )
    assert "Bash(gh api --method GET * --input*)" in claude["ask"]
    assert "Bash(glab api -X GET * -F*)" in claude["ask"]
    assert [rule for rule in claude["ask"] if not rule.startswith(excepted)] == []
