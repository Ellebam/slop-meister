"""Orchestrate preparation of fixed session configuration."""

from __future__ import annotations

import os
from pathlib import Path
import re
import shlex

from slopmeister.install import check
from slopmeister.install.models import InstallContext, InstallRequest
from slopmeister.install.payload import PayloadContext, add_native_payload, declaration, payload
from slopmeister.install.preflight import ROOTS, refuse, safe_path
from slopmeister.install.roles import (
    BYPASS,
    HOUSEKEEPING,
    HOUSEKEEPING_EXCEPTION,
    PROOF,
    PROOF_OWNER_EXCEPTION,
    PROOF_SOFT_DENY,
    SINGLE_COMMANDS,
    TERMINAL_INPUT,
    WEEKLY,
)
from slopmeister.install.service_actions import (
    ActionContext,
    action_payload,
    admit,
    instructions_entries,
)
from slopmeister.install.workspace import (
    prepare_directory,
    prepare_repository,
    record_push_branch,
    refresh_bypass,
    refresh_service_actions,
    write_workspace,
)
from slopmeister.paths import plot_declarations
from slopmeister.plots import acceptance, load_all
from slopmeister.render.settings import (
    bypass_rule,
    claude_token_denies,
    codex_rules,
    gitlab_denials,
    helper_rules,
    permission_contract,
)
from slopmeister.workstation import codex_hooks

# agy cuts one rules file above 24,000 bytes and also reads .agents/AGENTS.md up to a combined
# truncated budget above 53,000 bytes (including ~/.gemini/AGENTS.md). Keeping the split within
# [21,500, 23,500] bounds the continuation overlap and leaves a 4 KB margin below the proved pass.
AGY_FILE_LIMIT = 24_000
AGY_OVERFLOW_SPLIT = 23_500
AGY_OVERFLOW_MIN_SPLIT = 21_500
AGY_OVERFLOW_PATH = ".agents/AGENTS.md"
AGY_OVERFLOW_HEADER = b"# Agreement (continued)\n"
AGY_TOTAL_LIMIT = 36_000


def _utf8_boundary(data: bytes, offset: int) -> int:
    while offset < len(data) and (data[offset] & 0xC0) == 0x80:
        offset += 1
    return offset


def agreement_continuation(agreement: bytes) -> bytes | None:
    """Return the .agents/AGENTS.md tail when AGENTS.md exceeds agy's single-file read limit."""
    if len(agreement) <= AGY_FILE_LIMIT:
        return None
    newline = agreement.rfind(b"\n", AGY_OVERFLOW_MIN_SPLIT, AGY_OVERFLOW_SPLIT)
    start = newline + 1 if newline >= 0 else _utf8_boundary(agreement, AGY_OVERFLOW_SPLIT)
    return AGY_OVERFLOW_HEADER + agreement[start:]


def _agy_continuation(context: InstallContext) -> None:
    continuation = agreement_continuation(context.files["AGENTS.md"][0])
    if continuation is not None:
        context.files[AGY_OVERFLOW_PATH] = (continuation, 0o644)


def _context(req: InstallRequest) -> InstallContext:
    if req.dispatcher_jira and (req.action, req.target) != ("--directory", "slopmeister"):
        refuse("dispatcher Jira delivery requires a fresh Slopmeister directory")
    root, data = declaration(req.target)
    repo = Path(os.path.abspath(req.workspace))
    safe_path(repo)
    checking = req.action in ("--check", "--reload")
    directory = req.action == "--directory" or checking and not (repo / ".git").exists()
    target = data["target"]
    permission = "-" if directory else target.get("repository", {}).get("commit", "-")
    shipping = target.get("repository", {}).get("shipping", "deny")
    shipping = "deny" if directory or req.proof_owner else shipping
    grants = sorted(set(str(Path(path).resolve()) for path in req.grants))
    if any(not Path(path).is_dir() for path in grants):
        refuse("additional directory is missing")
    state = dict(
        version=check.VERSION,
        worktree=str(repo),
        plot=req.target,
        commit=permission,
        directory=directory,
        grants=grants,
        allocation=req.allocation,
        shipping=shipping,
        service_actions=target.get("service_actions", []),
        proof_owner=req.proof_owner,
        repository_add=not directory,
        source_root=str(root),
    )
    if req.session:
        state["session"] = req.session
    if req.manager_run:
        state["manager_run"] = req.manager_run
    if req.dispatcher_jira:
        state["dispatcher"] = True
    context = InstallContext(
        req, root, data, repo, directory, permission, shipping, grants, state=state
    )
    state["unattended"] = _unattended(context)
    return context


def _existing(context: InstallContext) -> bool:
    if context.request.action != "--check":
        return False
    request = check.CheckContext(
        context.repo,
        context.request.target,
        context.permission,
        context.grants,
        context.request.restore,
    )
    state = check.check(request)
    # Only a continuing worker needs its launch authority, so --abandon can still retire it.
    expected = False if state.get("dispatcher") else context.state["unattended"]
    refresh = context.request.refresh
    if refresh and state.get("unattended", False) != expected:
        refuse(
            "the plot's unattended opt-in changed; preserve this workspace and start a fresh "
            "session"
        )
    if refresh and state.get("service_actions", []) != context.data["target"].get(
        "service_actions", []
    ):
        refuse(
            "selected service actions changed; preserve this workspace and start a fresh session"
        )
    push = context.request.push_branch
    if push:
        if context.directory:
            refuse("a directory session has no branch to push")
        record_push_branch(context.repo, check.state_directory(context.repo)[0], state, push)
    if context.request.refresh and expected:
        source = context.root / "src/permissions.toml"
        keep_gitlab = not codex_hooks.gitlab_guarded(Path.home())
        denials = gitlab_denials(source) if keep_gitlab else ""
        token_denies = claude_token_denies(source)
        refresh_bypass(
            context.repo,
            check.state_directory(context.repo)[0],
            denials,
            keep_gitlab=keep_gitlab,
            claude_denies=token_denies,
        )
    if context.request.refresh and context.state["service_actions"]:
        files = _action_payload(context)[0]
        if _has_delivered_actions(files):
            files.update(instructions_entries(context.root))
        refresh_service_actions(context.repo, check.state_directory(context.repo)[0], files)
    return True


def _validate_allocation(context: InstallContext) -> None:
    allocation = context.request.allocation
    if allocation is not None and (
        not re.fullmatch(r"[A-Za-z0-9._-]+", allocation)
        or allocation in ROOTS
        or allocation in (".", "..")
    ):
        refuse("allocation must be a safe basename outside the configuration roots")


def _dispatcher_actions(context: InstallContext) -> tuple[dict, dict, dict[str, str] | str]:
    directory = plot_declarations(context.root / "plots")
    selected = [
        ActionContext(
            context.root, name, {"service_actions": ["jira-read"]}, context.repo, namespaced=True
        )
        for name, data in load_all(directory).items()
        if "jira-read" in data.get("target", {}).get("service_actions", [])
    ]
    if not selected:
        return {}, {}, {}
    try:
        admit()
    except ValueError:
        return (
            {},
            {},
            "\n".join(f"{item.plot}: Jira reader unavailable; report unknown" for item in selected),
        )
    return action_payload(selected[0], selected)


def _action_payload(context: InstallContext) -> tuple[dict, dict, dict[str, str] | str]:
    if context.request.dispatcher_jira:
        return _dispatcher_actions(context)
    actions = context.state["service_actions"]
    if not actions:
        return {}, {}, {}
    admit()
    return action_payload(
        ActionContext(context.root, context.request.target, context.data["target"], context.repo)
    )


def _has_delivered_actions(files: dict) -> bool:
    return any(path.startswith(".codex/service-actions/") for path in files)


def _service_actions(context: InstallContext) -> None:
    files, permissions, instructions = _action_payload(context)
    if not instructions:
        return
    if files:
        context.files.update(files)
        if _has_delivered_actions(files):
            context.files.update(instructions_entries(context.root))
    for key, rules in permissions.items():
        context.settings.setdefault("permissions", {}).setdefault(key, []).extend(rules)
    for native, agreement in ((".codex", "AGENTS.md"), (".claude", "CLAUDE.md")):
        text = instructions[native] if isinstance(instructions, dict) else instructions
        content, mode = context.files[agreement]
        context.files[agreement] = (content + b"\n" + text.encode(), mode)
    if not permissions.get("ask"):
        return
    allow = context.settings.setdefault("autoMode", {}).setdefault("allow", ["$defaults"])
    policies = permission_contract(context.root / "src/permissions.toml")["service_action"]
    allow.extend(
        entry["credential_allow"]
        for entry in policies
        if entry["action"] in context.state["service_actions"]
    )


def _role_rules(context: InstallContext) -> None:
    """Apply the contract entries whose decision depends on this session's role."""
    request = context.request
    sender = request.dispatcher_jira
    contract = permission_contract(context.root / "src/permissions.toml")
    changed = {}
    for entry in contract["command"]:
        if request.proof_owner and (entry.get("remote_write") or entry.get("terminal_input")):
            changed[entry["prefix"]] = {**entry, "decision": "deny"}
        elif sender and entry.get("terminal_input"):
            changed[entry["prefix"]] = {**entry, "decision": "allow"}
    if sender:
        _helper_rules(context)
    if not changed:
        return
    # Codex takes the strictest matching rule, so the session's file replaces the shared one.
    contract["command"] = [changed.get(entry["prefix"], entry) for entry in contract["command"]]
    context.files[".codex/rules/permissions.rules"] = (codex_rules(contract).encode(), 0o644)
    permissions = context.settings.setdefault("permissions", {})
    for prefix, entry in changed.items():
        forms = (f"Bash({prefix})", f"Bash({prefix} *)")
        permissions.setdefault(entry["decision"], []).extend(forms)


def _helper_rules(context: InstallContext) -> None:
    """A dispatcher runs its checkout's session helpers by rule, in Claude only."""
    permissions = context.settings.setdefault("permissions", {})
    allow, ask = helper_rules(shlex.quote(str(context.root)))
    permissions.setdefault("allow", []).extend(allow)
    permissions.setdefault("ask", []).extend(ask)


def _unattended(context: InstallContext) -> bool:
    """A plot opts in to bypass mode, every other session asks first.
    The standing dispatcher always asks first, whatever its plot opts in to for workers."""
    return not context.request.dispatcher_jira and context.data["target"].get("unattended") is True


def _codex_bypass(context: InstallContext) -> None:
    """Keep fallback denials until the installed guard checks GitLab routes."""
    if not _unattended(context):
        return
    keep_gitlab = not codex_hooks.gitlab_guarded(Path.home())
    for name, (content, mode) in context.files.items():
        if name.startswith(".codex/rules/"):
            lines = content.decode().splitlines(keepends=True)
            kept = "".join(bypass_rule(line, keep_gitlab=keep_gitlab) for line in lines)
            context.files[name] = (kept.encode(), mode)


def _weekly_role(request: InstallRequest) -> tuple[str, ...]:
    """The text and exception of the one weekly role, the launcher refuses both together."""
    if request.weekly_update:
        return (WEEKLY,)
    if request.weekly_housekeeping:
        return HOUSEKEEPING, HOUSEKEEPING_EXCEPTION
    return ()


def _terminal_role(context: InstallContext) -> None:
    owner = context.request.proof_owner
    text = TERMINAL_INPUT + "\n" + (BYPASS if _unattended(context) else SINGLE_COMMANDS)
    text += "\n" + PROOF.format(name=owner["name"]) if owner else ""
    weekly = _weekly_role(context.request)
    text += "\n" + weekly[0] if weekly else ""
    # A companion added later reads the role from the saved state, as for a proof owner.
    if context.request.weekly_housekeeping:
        context.state["weekly_housekeeping"] = True
    for agreement in ("AGENTS.md", "CLAUDE.md"):
        content, mode = context.files[agreement]
        context.files[agreement] = (content + text.encode() + b"\n", mode)
    mode = context.settings.setdefault("autoMode", {})
    allow = mode.setdefault("allow", ["$defaults"])
    allow.extend(weekly[1:])
    if owner:
        mode.setdefault("soft_deny", ["$defaults"]).append(PROOF_SOFT_DENY)
    else:
        allow.append(PROOF_OWNER_EXCEPTION)


def prepare(request: InstallRequest) -> None:
    context = _context(request)
    if _existing(context):
        return
    _validate_allocation(context)
    payload_context = PayloadContext(
        context.root,
        request.target,
        context.permission,
        context.directory,
        context.shipping,
        acceptance(context.data),
    )
    context.files, context.settings = payload(payload_context)
    _terminal_role(context)
    _role_rules(context)
    _service_actions(context)
    _agy_continuation(context)
    if context.directory:
        prepare_directory(context)
    elif not prepare_repository(context):
        return
    add_native_payload(context)
    _codex_bypass(context)
    write_workspace(context)
    check.check(
        check.CheckContext(context.repo, request.target, context.permission, context.grants)
    )
    print("Slopmeister configuration prepared")
