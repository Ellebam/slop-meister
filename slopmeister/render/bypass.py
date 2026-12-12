"""Bypass-mode rule transforms for Claude and Codex sessions."""

from __future__ import annotations

from collections.abc import Callable
from pathlib import Path

GITLAB_API_DENIED = (
    "GitLab can return CI variable, trigger and token values to an API read, which only the op "
    "route may release, so a bypass session refuses every GitLab API call"
)
GITLAB_API_RULE = 'prefix_rule(pattern=["glab", "api"'
GITLAB_CI_GET_RULES = (
    'prefix_rule(pattern=["glab", "ci", "get"]',
    'prefix_rule(pattern=["glab", "pipe", "get"]',
    'prefix_rule(pattern=["glab", "pipeline", "get"]',
)
GITLAB_FALLBACK_RULES = (GITLAB_API_RULE, *GITLAB_CI_GET_RULES)


def without_menus(permissions: dict, extra_denies: tuple[str, ...] = ()) -> None:
    """An ask rule shows a menu even in bypass mode, so bypass sessions and bots keep none.

    The contract puts GitLab secret-route token denies directly in permissions.deny, so bypass
    sessions drop all ask menus and strip any legacy per-GET glab api denies during refresh.
    """
    permissions.pop("ask", None)
    if "deny" in permissions or extra_denies:
        deny = [
            r
            for r in permissions.get("deny", [])
            if not r.startswith(("Bash(glab api --method GET ", "Bash(glab api -X GET "))
        ]
        deny.extend(rule for rule in extra_denies if rule not in deny)
        permissions["deny"] = deny


def _forbid(line: str, decision: str) -> str:
    head = line[: line.index(f', decision="{decision}"')]
    return f'{head}, decision="forbidden", justification="{GITLAB_API_DENIED}")\n'


def bypass_rule(line: str, *, keep_gitlab: bool = False) -> str:
    """Codex refuses a prompt rule in bypass mode, so a Codex rule line keeps only allow and
    deny. When the host Codex guard is not yet upgraded to check GitLab secret routes, keep
    the fallback GitLab API and `glab ci get` denials; once upgraded, drop legacy denials."""
    if not keep_gitlab and GITLAB_API_DENIED in line:
        return ""
    if keep_gitlab and line.startswith(GITLAB_CI_GET_RULES) and 'decision="allow"' in line:
        return _forbid(line, "allow")
    if 'decision="prompt"' not in line:
        return line
    return _forbid(line, "prompt") if keep_gitlab and line.startswith(GITLAB_API_RULE) else ""


def gitlab_denials(
    source: Path,
    load_contract: Callable[[Path], dict],
    render_codex: Callable[[dict], str],
) -> str:
    """Fallback Codex rule lines refusing GitLab API and `glab ci get` before home:install
    updates Codex's PreToolUse guard."""
    lines = render_codex(load_contract(source)).splitlines(keepends=True)
    return "".join(
        bypass_rule(line, keep_gitlab=True)
        for line in lines
        if line.startswith(GITLAB_FALLBACK_RULES)
    )


def claude_token_denies(
    source: Path,
    load_contract: Callable[[Path], dict],
    forms_for: Callable[[dict, list[str] | None], list[str]],
) -> tuple[str, ...]:
    """Claude Bash deny rules generated from contract `deny_tokens` entries."""
    contract = load_contract(source)
    return tuple(
        f"Bash({form})"
        for entry in contract["command"]
        if "deny_tokens" in entry
        for form in forms_for(entry, entry["deny_tokens"])
    )
