"""Render the permission contract into agy's rule syntax."""

from pathlib import Path
import re

HOOK = "slopmeister-guard"
# agy runs this PreToolUse hook before each shell command, see slopmeister/session/agy_guard.py.
GUARD = {
    "PreToolUse": [
        {
            "matcher": "run_command",
            "hooks": [
                {
                    "type": "command",
                    "command": "~/.local/bin/slopmeister-prompt agy-guard",
                    "timeout": 10,
                }
            ],
        }
    ]
}


def agy_refused(contract: dict, entry: dict) -> bool:
    """agy has no menus and no role rules. So an agy worker refuses direct `deny` entries and
    `terminal_input` (lifted inside bot homes by `agy_guard`). Other `needs_intent` prefixes,
    including `op desktop`, `gh api` and `glab api`, run on agent judgment, while token denies
    refuse branch-protection bypasses, unreviewed GitHub API writes and GitLab secret routes."""
    del contract
    return entry["decision"] == "deny" or bool(entry.get("terminal_input"))


def agy_token_denies(entry: dict, except_prefixes: tuple[str, ...] = ()) -> list[str]:
    """The guard hook finds a restricted token anywhere after the prefix, covering `allow_unless`,
    `ask_when`, `refuse_without_review` and `deny_tokens`."""
    tokens = entry.get("allow_unless", entry.get("ask_when", []))
    tokens = tokens + entry.get("refuse_without_review", []) + entry.get("deny_tokens", [])
    prefix = entry["prefix"]
    if except_prefixes:
        # Agy denies always win. Let each explicit GET entry decide its own flags.
        reads = "|".join(re.escape(read) for read in except_prefixes)
        return [
            f"command(regex:^(?!(?:{reads})(?: |$)){re.escape(prefix)} (?s:.* )?{re.escape(flag)})"
            for flag in tokens
        ]
    forms = []
    for token in tokens:
        # A flag starts its own word. Any other token can sit inside a path.
        shapes = (" {}*", " * {}*") if token.startswith("-") else (" *{}*",)
        forms.extend(f"command({prefix}{shape.format(token)})" for shape in shapes)
    return forms


def agy_settings(contract: dict) -> dict:
    """agy takes the contract in its own rule syntax. agy 1.5 applies none of these lists itself,
    so the guard hook enforces the command denies of the global file and allows the rest.
    Like Claude and Codex workers, launched sessions run without menus or a sandbox, so other
    commands and web reads are allowed and the agent judges a needs_intent command under the
    agreement. Private-memory `apply_patch` writes are refused per-target by `agy_guard` via
    `memory_guard`, matching Codex instead of blanket-denying `apply_patch`. The feedback survey
    is off, because the operator sends Google no more data than agy needs to work."""
    allow, deny = ["command(*)", "read_url(*)"], []
    github_reads = tuple(
        entry["prefix"]
        for entry in contract["command"]
        if entry["prefix"].startswith("gh api ") and entry["prefix"].endswith(" GET")
    )
    for entry in contract["command"]:
        if agy_refused(contract, entry):
            deny.append(f"command({entry['prefix']})")
        else:
            allow.append(f"command({entry['prefix']})")
            deny.extend(
                agy_token_denies(entry, github_reads if entry["prefix"] == "gh api" else ())
            )
    for entry in contract["self_release"]:
        # The fixed entry runs by its absolute path, one regex word per command word.
        words = ["regex:.*/bin/slopmeister", *(re.escape(part) for part in entry["prefix"].split())]
        rules = deny if entry["decision"] == "deny" else allow
        rules.append(f"command({' '.join(words).replace(chr(92) + '-', '-')})")
    for entry in contract.get("service_action", []):
        # One regex word matches one command word, here an entry point called by its path.
        path = re.escape(f"/service-actions/{entry['action']}/entry.py").replace("\\-", "-")
        deny.append(f"command(regex:.*{path})")
    return {
        "permissions": {"allow": allow, "deny": deny},
        "toolPermission": "always-proceed",
        "enableTerminalSandbox": False,
        "showFeedbackSurvey": False,
        # A worker never spends paid AI credits once the plan quota runs out.
        "useG1Credits": False,
    }


def agy_home_denies(contract: dict, home: Path) -> list[str]:
    """agy matches an absolute folder and everything below it, so the private memory folders
    are expanded up to their first wildcard, beside the launcher state. The home install writes
    these into agy's global settings and every launch passes them again."""
    roots = [home / ".local/state/slopmeister"]
    for path in contract["private_memory"]["paths"]:
        parts = Path(path).parts[1:]
        fixed = parts[: next((i for i, part in enumerate(parts) if "*" in part), len(parts))]
        roots.append(home.joinpath(*fixed))
    return [f"write_file({root})" for root in roots]


def agy_path_denies(contract: dict, home: Path, workspace: Path) -> list[str]:
    """A launch also adds advisory write_file denies for the fixed skill and service-action
    folders that the installer locks read-only and protects from Claude edits."""
    roots = [
        workspace / native / "skills" / name
        for native in (".agents", ".claude")
        for name in ("ci-rerun", "deliver")
    ]
    roots += [workspace / native / "service-actions" for native in (".codex", ".claude")]
    return agy_home_denies(contract, home) + [f"write_file({root})" for root in roots]
