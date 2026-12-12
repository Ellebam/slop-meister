"""Build the rendered configuration payload for a selected plot."""

from __future__ import annotations

import csv
import json
import os
from pathlib import Path
import re
import shlex
import stat

from slopmeister.install import snapshot as session_snapshot
from slopmeister.install.models import InstallContext, PayloadContext, ToolPayload
from slopmeister.install.preflight import refuse, safe_path
from slopmeister.paths import ROOT, plot_declarations
from slopmeister.plots import load_all
from slopmeister.removal import SCRATCH
from slopmeister.render.settings import (
    ASKED,
    NATIVE,
    exception_forms,
    native_tools,
    permission_contract,
    without_menus,
)

GIT_HISTORY_COMMANDS = ("commit", "merge", "rebase", "cherry-pick", "revert", "am", "pull")
# Sessions commit their recorded vault paths when they hand back finished work. Only this
# subcommand, which takes named paths, runs without a question, see docs/vault-version-control.md.
VAULT_COMMIT = ".vault-git/bin/slopmeister-vault"
# The stop sends SIGTERM, waits five seconds and needs up to two Orca calls of eight seconds.
RESUME_HOOK_SECONDS = 60
# Sessions check a note before each vault edit. Codex never matches a rule against a word with
# "~", so the session line names the absolute command that both tools allow.
VAULT_GIT = ".vault-git/bin/vaultgit"
VAULT_STATUS = ["status", "--porcelain", "--untracked-files=all", "--"]
DENY_COMMIT = (
    "Agent commit permission for this plot is deny: the agent has no standing authority to create "
    "commits or push, and only the operator can tell it to. When the operator explicitly asks for "
    "a commit or push in this conversation, run that command through the native tool action. The "
    "configured reviewer checks that the operator explicitly approved that exact command once; "
    "without that instruction leave the change uncommitted and report it. Approval does not "
    "change the saved permission."
)
# Reload reads the launched value back from this line, see slopmeister/install/reload.py.
ACCEPTANCE_LINE = "Hypergrowth acceptance for this plot is "
DIRECTORY_SHIPPING = (
    "Agent shipping permission for this session is deny. No push or PR write, including during "
    "harvest."
)


def declaration(target: str) -> tuple[Path, dict]:
    declarations = plot_declarations()
    data = load_all(declarations).get(target, {})
    if "target" not in data:
        refuse("a declared launchable plot is required")
    return ROOT, data


def permission_paragraph(context: PayloadContext) -> bytes:
    if context.directory:
        commit = "This session runs outside any repository. There is nothing to commit."
    elif context.permission == "allow":
        commit = (
            "Agent commit permission for this plot is allow. Agent commits are allowed in this "
            "session's repository. This grants no push, merge or other remote write."
        )
    else:
        commit = DENY_COMMIT
    if context.directory:
        shipping = DIRECTORY_SHIPPING
    elif context.shipping == "allow" and context.permission == "allow":
        shipping = (
            "Agent shipping permission for this session is allow. Ordinary push and PR "
            "create/update are allowed only for the saved repository and current non-default "
            "task branch through deliver. The helper refuses main and the default branch. On "
            "another forge its push-only command pushes the branch recorded at launch and new "
            "pre-release tags at HEAD. After a deliver "
            "refusal, fix the cause it names or report it, never push the branch directly with "
            "git push. Merge and harvest remain "
            "operator-controlled, and in some plots the operator's acceptance orders them."
        )
    else:
        shipping = (
            "Agent shipping permission for this session is deny: there is no standing authority "
            "to push or create or update a PR. An explicit operator instruction may approve the "
            "fixed deliver command once; approval changes no saved permission and grants no "
            "merge or stronger remote action."
        )
    vault = shlex.quote(str(Path.home() / VAULT_COMMIT))
    check = shlex.join([str(Path.home() / VAULT_GIT), *VAULT_STATUS])
    lines = (
        f"\n{ACCEPTANCE_LINE}{context.acceptance}, as the Hypergrowth rule of the plot-session "
        "skill defines it.",
        f"\nUse {vault} commit for named vault commits.",
        f"\nCheck a vault note before you edit it with {check} <path>.",
    )
    return (commit + "\n" + shipping + "".join(lines)).encode()


def _manifest(context: PayloadContext) -> tuple[list[dict[str, str]], set[str]]:
    manifest = context.root / "dist/manifest.tsv"
    safe_path(manifest)
    with manifest.open() as stream:
        rows = list(csv.DictReader(stream, delimiter="\t"))
    varied = {
        row["name"].removeprefix(context.target + "/")
        for row in rows
        if row["kind"] == "target-skill" and row["plot"] == context.target
    }
    return rows, varied


def _skill_names(rows: list[dict[str, str]], varied: set[str]) -> list[str]:
    names = {row["name"] for row in rows if row["kind"] == "skill"}
    if not names:
        refuse("rendered shared skills are incomplete")
    return sorted(names | varied)


def _skill_source(tool: ToolPayload, name: str, varied: set[str]) -> Path:
    source = tool.context.root / "dist" / tool.tool
    if name in varied:
        return source / "targets" / tool.context.target / "skills" / name
    return source / "skills" / name


def _scan_skill_dir(
    directory: Path, prefix: str, files: dict, stack: list[tuple[Path, str]]
) -> None:
    with os.scandir(directory) as entries:
        for entry in entries:
            path = Path(entry.path)
            mode = entry.stat(follow_symlinks=False).st_mode
            if stat.S_ISLNK(mode):
                refuse("symlinked configuration path: " + str(path))
            relative = f"{prefix}/{entry.name}"
            if stat.S_ISDIR(mode):
                stack.append((path, relative))
                continue
            if not stat.S_ISREG(mode):
                refuse("unsafe skill payload: " + str(path))
            files[relative] = (path.read_bytes(), stat.S_IMODE(mode))


def _add_skill(files: dict, source: Path, destination: str) -> None:
    safe_path(source)
    if not (source / "SKILL.md").is_file():
        refuse("rendered skill entrypoint is missing: " + str(source))
    stack = [(source, destination)]
    while stack:
        directory, prefix = stack.pop()
        _scan_skill_dir(directory, prefix, files, stack)


def _tool_payload(tool: ToolPayload) -> None:
    context = tool.context
    source = context.root / "dist" / tool.tool / "plots" / (context.target + ".md")
    safe_path(source)
    tool.files[tool.agreement] = (
        source.read_bytes().rstrip(b"\n") + b"\n\n" + permission_paragraph(context) + b"\n",
        0o644,
    )
    rows, varied = _manifest(context)
    for name in _skill_names(rows, varied):
        if not re.fullmatch("[a-z0-9-]+", name):
            refuse("unsafe skill name in rendered manifest")
        skill = _skill_source(tool, name, varied)
        _add_skill(tool.files, skill, tool.native + "/skills/" + name)


def payload(context: PayloadContext) -> tuple[dict[str, tuple[bytes, int]], dict]:
    files: dict[str, tuple[bytes, int]] = {}
    _tool_payload(ToolPayload(files, context, "claude", ".claude", "CLAUDE.md"))
    _tool_payload(ToolPayload(files, context, "codex", ".agents", "AGENTS.md"))
    source = context.root / "dist/codex/rules/permissions.rules"
    safe_path(source)
    files[".codex/rules/permissions.rules"] = (source.read_bytes(), 0o644)
    settings_path = context.root / "dist/claude/settings.json"
    safe_path(settings_path)
    settings = json.loads(settings_path.read_text())
    if not isinstance(settings, dict):
        refuse("rendered Claude settings must be an object")
    return files, settings


def add_native_payload(context: InstallContext) -> None:
    settings = context.settings
    settings["claudeMdExcludes"] = settings.get("claudeMdExcludes", []) + [
        str(context.repo / "**"),
        *(str(Path(path) / "**") for path in context.grants),
    ]
    _add_git_approval(context)
    permissions = settings.pop("permissions", {})
    permissions.setdefault("deny", []).append("Edit(~/.local/state/slopmeister/**)")
    scratch = context.repo / SCRATCH
    safe_path(scratch)
    if scratch.exists():
        refuse("session scratch directory already exists")
    writable = [str(scratch)]
    editable = list(dict.fromkeys((str(context.repo), *context.grants, *writable)))
    permissions["allow"].extend("Edit(/" + path + "/**)" for path in editable)
    permissions.setdefault("additionalDirectories", []).extend([*context.grants, *writable])
    hooks = settings.pop("hooks", {})
    assert context.state_dir is not None
    root = context.state_dir / session_snapshot.DIRECTORY
    session_snapshot.bake(context.files, root, companion=bool(context.request.session))
    _add_settings(context, (permissions, hooks, writable))


def _native_rules(context: InstallContext, permissions: dict) -> None:
    review = [str(context.root / "bin/slopmeister"), "review", "review"]
    attach = [review[0], "repository", "add"]
    policies = permission_contract(context.root / "src/permissions.toml")["self_release"]
    for name, command, decision, why in (
        ("review.rules", review, "allow", "Slopmeister read-only cross-tool review"),
        (
            "review-replace.rules",
            [review[0], "review", "replace"],
            "allow",
            "Removes only this launcher task's own review result, under the review rule.",
        ),
        (
            "review-council.rules",
            [review[0], "review", "council"],
            "allow",
            "Read-only council of each tool's default model",
        ),
        (
            "vault-commit.rules",
            [str(Path.home() / VAULT_COMMIT), "commit"],
            "allow",
            "Slopmeister named-path vault commit",
        ),
        (
            "vault-adopt.rules",
            [str(Path.home() / VAULT_COMMIT), "adopt"],
            "allow",
            "Commits only named notes whose content another host already committed",
        ),
        (
            "vault-status.rules",
            [str(Path.home() / VAULT_GIT), *VAULT_STATUS],
            "allow",
            "Read-only vault note status",
        ),
        *(
            (
                "self-release.rules",
                [review[0], *policy["prefix"].split(), str(context.repo)],
                policy["decision"],
                policy["why"],
            )
            for policy in policies
        ),
        (
            "repository-add.rules",
            attach,
            "needs_intent",
            "Add only the exact repository the operator approved for this session.",
        ),
    ):
        rule = f"prefix_rule(pattern={json.dumps(command)}, "
        rule += f"decision={json.dumps(NATIVE[decision])}, "
        rule += f"justification={json.dumps(why)})\n"
        path = f".codex/rules/{name}"
        previous = context.files.get(path, (b"", 0o644))[0]
        context.files[path] = (previous + rule.encode(), 0o644)
        tail = "" if name == "self-release.rules" else " *"
        if command is not attach:
            permissions.setdefault(ASKED[decision], []).append(f"Bash({shlex.join(command)}{tail})")
    # Codex cannot match an option inside the command, so only Claude splits the attach rule.
    # --push-branch retargets a companion's push, which push-only then trusts. The parser
    # accepts any abbreviation, and no other option starts with --p.
    attach_rule = {"prefix": shlex.join(attach), "allow_unless": ["--p"]}
    permissions["allow"].append(f"Bash({attach_rule['prefix']} *)")
    permissions.setdefault("ask", []).extend(f"Bash({f})" for f in exception_forms(attach_rule))


def _ci_rerun_rules(context: InstallContext, permissions: dict) -> None:
    policy = permission_contract(context.root / "src/permissions.toml")["ci_rerun"]
    rules = []
    for native in (".agents", ".claude"):
        directory = context.repo / native / "skills/ci-rerun"
        for fixed in (directory, context.repo / native / "skills/deliver"):
            permissions.setdefault("deny", []).append("Edit(/" + str(fixed) + "/**)")
        if not context.directory and not context.request.proof_owner:
            command = ["python3", str(directory / "scripts" / "ci_rerun.py")]
            permissions.setdefault("allow", []).append("Bash(" + shlex.join(command) + " *)")
            rules.append(
                f'prefix_rule(pattern={json.dumps(command)}, decision="allow", '
                f"justification={json.dumps(policy['why'])})"
            )
    context.files[".codex/rules/ci-rerun.rules"] = (("\n".join(rules) + "\n").encode(), 0o644)


def _add_settings(context: InstallContext, values: tuple[dict, dict, list[str]]) -> None:
    permissions, hooks, writable = values
    # Launched Claude sessions run without the Bash sandbox, see docs/plot-shape.md. Stated
    # explicitly because --settings wins over a home setting that would otherwise re-enable it.
    _native_rules(context, permissions)
    _ci_rerun_rules(context, permissions)
    # Ask rules show a menu even in bypass mode, so only an unattended plot drops them.
    if context.state["unattended"]:
        without_menus(permissions)
        # Claude combines the home and launch lists. Ask-first launches supply their own
        # marker even when the user opted out of the built-ins at home.
        mode = context.settings.get("autoMode", {})
        if "soft_deny" in mode:
            mode["soft_deny"] = [rule for rule in mode["soft_deny"] if rule != "$defaults"]
    access = {"permissions": permissions, "hooks": hooks, "sandbox": {"enabled": False}}
    if "autoMode" in context.settings:
        access["autoMode"] = context.settings.pop("autoMode")
    context.files[".claude/access-settings.json"] = ((json.dumps(access) + "\n").encode(), 0o644)
    # A plain resume, as Orca's account switch starts it, loads only these project settings, so
    # their hook stops a worker that lost its access settings. See docs/claude-accounts.md.
    stop = shlex.join([str(context.root / "bin/slopmeister"), "account-resume", "stop"])
    resume = {"type": "command", "command": stop, "timeout": RESUME_HOOK_SECONDS}
    context.settings["hooks"] = {"SessionStart": [{"matcher": "resume", "hooks": [resume]}]}
    settings = json.dumps(context.settings, indent=2) + "\n"
    context.files[".claude/settings.json"] = (settings.encode(), 0o644)
    codex = native_tools(context, writable).decode()
    servers = context.data.get("target", {}).get("mcp_servers", {})
    if servers:
        plot = json.dumps({"mcpServers": servers}) + "\n"
        context.files[".claude/plot-mcp.json"] = (plot.encode(), 0o644)
    # Plot servers stay optional, so a host without the tool still starts the session. Literal
    # characters keep TOML valid, which forbids the surrogate escapes JSON uses outside the BMP.
    for name, server in servers.items():
        command, args = (json.dumps(server[key], ensure_ascii=False) for key in ("command", "args"))
        codex += f"\n[mcp_servers.{name}]\ncommand={command}\nargs={args}\n"
    context.files[".codex/config.toml"] = (codex.encode(), 0o644)


SHIP_ENTRY = Path("skills", "deliver", "scripts", "deliver.py")
SHIP_ALLOW = (
    "The fixed deliver helper pushes HEAD without force only to this session's recorded branch, "
    "creates or updates its pull request and pushes new pre-release tags at HEAD, and refuses "
    "main, the default branch and every other checkout"
)


def deliver_helpers(repo: Path) -> list[list[str]]:
    return [["python3", str(repo / tree / SHIP_ENTRY)] for tree in (".agents", ".claude")]


def gated_git(permission: str, shipping: str, repo: Path) -> list[list[str]]:
    """The Git and deliver commands of a repository session that need the operator's order.
    Claude and Codex ask for them, OpenCode and agy refuse them."""
    allowed = permission == "allow" and shipping == "allow"
    commands = list(GIT_HISTORY_COMMANDS) if permission == "deny" else []
    # With commit and shipping allowed, the agent judges a raw push, the force push included.
    commands += [] if allowed else ["push"]
    patterns = [
        pattern
        for command in commands
        for pattern in (["git", command], ["git", "-C", str(repo), command])
    ]
    return patterns + ([] if allowed else deliver_helpers(repo))


def _add_git_approval(context: InstallContext) -> None:
    if context.directory:
        return
    allowed = context.permission == "allow" and context.shipping == "allow"
    patterns = gated_git(context.permission, context.shipping, context.repo)
    ship = deliver_helpers(context.repo)
    contract = permission_contract(context.root / "src/permissions.toml")
    why = json.dumps(
        f"Explicit operator intent required. {contract['order']} {contract['board_action']}"
    )
    tail = f', decision="prompt", justification={why})'
    rules = ["prefix_rule(pattern=" + json.dumps(pattern) + tail for pattern in patterns]
    if allowed:
        tail = f', decision="allow", justification={json.dumps(SHIP_ALLOW)})'
        rules += ["prefix_rule(pattern=" + json.dumps(pattern) + tail for pattern in ship]
        allow = ["Bash(" + shlex.join(pattern) + " *)" for pattern in ship]
        context.settings.setdefault("permissions", {}).setdefault("allow", []).extend(allow)
    context.files[".codex/rules/git-permission.rules"] = (("\n".join(rules) + "\n").encode(), 0o644)
    asks = ["Bash(" + " ".join(pattern) + " *)" for pattern in patterns]
    context.settings.setdefault("permissions", {}).setdefault("ask", []).extend(asks)
