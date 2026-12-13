"""Parse the launcher's command line and refuse arguments before anything is prepared."""

from __future__ import annotations

from pathlib import Path
import re
import tomllib
import uuid

from slopmeister.launch import confirm
from slopmeister.launch.model import Launch, Stop, die, plain
from slopmeister.session import prompt_record
from slopmeister.session.remote_ssh import ALIAS as SESSION_NAME

USAGE = (
    "usage: slopmeister plot-session [<repo-path>] <plot> <name> "
    "[--redispatch [--resume <session-id>] | --reload | --confirm | --abandon --handoff <path>] "
    "[--directory] [--confirm-timeout <seconds>] "
    "[--weekly-update | --weekly-housekeeping] "
    "[--proof-for <name>] [--managed-by [<env>:]bot:<name>] "
    "[--tool claude|codex|opencode|agy] "
    "[--host <alias>] [--model <model> | [--kind <kind>] [--tier default|light <reason>]] "
    "[--repository <path>] "
    "[--push-branch <main-checkout> <branch>] "
    "[--issue <n> | --issue-id <n> | --note <path>] [-- <extra tool args>]"
)
SOURCES = {
    "--add-dir", "--settings", "--setting-sources", "--system-prompt", "--system-prompt-file",
    "--append-system-prompt", "--append-system-prompt-file", "--plugin-dir", "--agents",
    "--agent", "--mcp-config", "--no-strict-mcp-config", "--cd", "--profile",
}  # fmt: skip
CLAUDE_OWNED = {
    "--worktree", "--resume", "--continue", "--bare", "--safe-mode", "--restricted",
    "--disable-slash-commands", "--session-id", "--name", "--remote-control", "--fork-session",
    "--allowedTools", "--allowed-tools", "--disallowedTools", "--disallowed-tools", "--tools",
    "--teleport", "--from-pr", "--cloud", "--environment", "--bg", "--background", "--desktop",
}  # fmt: skip
# The plot's unattended opt-in alone chooses between ask-first and bypass mode.
CLAUDE_APPROVAL_FLAGS = {
    "--permission-mode", "--dangerously-skip-permissions", "--allow-dangerously-skip-permissions",
}  # fmt: skip
PROTECTED = {
    "project_root_markers", "project_doc_fallback_filenames", "project_doc_max_bytes",
    "developer_instructions", "model_instructions_file", "experimental_instructions_file",
    "skills", "plugins", "agents", "mcp_servers", "profiles", "projects", "hooks", "auto_review",
    "approval_policy", "sandbox_mode", "sandbox_workspace_write",
}  # fmt: skip
# The launcher sets Codex access, and the client refuses a second access flag beside it.
ACTION_FLAGS = {
    "--ask-for-approval", "--sandbox", "--full-auto", "--yolo",
    "--dangerously-bypass-approvals-and-sandbox",
}  # fmt: skip
MODEL_KEY = re.compile(r"""^\s*(?:model|"model"|'model')\s*=""")
EFFORT_KEY = re.compile(
    r"""^\s*(?:model_reasoning_effort|"model_reasoning_effort"|'model_reasoning_effort')\s*="""
)
SPLIT_SELECTORS = {"--model", "-m", "--effort", "-c", "--config"}
MCP_KEY = re.compile(r"""^\s*(?:mcp_servers|"mcp_servers"|'mcp_servers')\s*\.""")


def usage() -> Stop:
    return Stop(2, USAGE)


def _value(args: list[str]) -> str:
    if len(args) < 2:
        raise usage()
    return args[1]


def _model(launch: Launch, args: list[str]) -> None:
    if launch.model_set:
        raise die("--model may be supplied only once")
    if len(args) < 2:
        raise die("--model requires a value")
    launch.model, launch.model_set = args[1], True


def _issue(launch: Launch, flag: str, args: list[str]) -> None:
    if flag == "--issue" and not launch.issue and not launch.issue_id:
        launch.issue = launch.issue_id = _value(args)
        return
    if flag == "--issue-id" and not launch.issue_id:
        launch.issue_id = _value(args)
        return
    raise usage()


def _repository(launch: Launch, args: list[str]) -> int:
    if args[0] == "--repository":
        launch.repositories.append(_value(args))
        return 2
    if len(args) < 3:
        raise usage()
    repo = str(Path(args[1]).expanduser().resolve())
    if repo in launch.push_branches:
        raise die("--push-branch may name each repository once")
    launch.push_branches[repo] = args[2]
    return 3


def _tier(launch: Launch, args: list[str]) -> int:
    if launch.tier:
        raise die("--tier may be supplied only once")
    if len(args) < 3:
        raise usage()
    if not args[1]:
        raise die("--tier must be default or light, got ''")
    launch.tier, launch.tier_reason = args[1], args[2]
    return 3


def _confirm_timeout(launch: Launch, args: list[str]) -> int:
    if launch.confirm_timeout is not None:
        raise die("--confirm-timeout may be supplied only once")
    launch.confirm_timeout = confirm.parse_wait(_value(args), "--confirm-timeout")
    return 2


def _tool(launch: Launch, args: list[str]) -> int:
    launch.tool, launch.tool_set = _value(args), True
    return 2


WIDE = {
    "--repository": _repository, "--push-branch": _repository, "--tier": _tier,
    "--confirm-timeout": _confirm_timeout, "--tool": _tool,
}  # fmt: skip


def _option(launch: Launch, args: list[str]) -> int:
    flag = args[0]
    if flag in WIDE:
        return WIDE[flag](launch, args)
    if flag == "--directory":
        launch.directory_requested = True
        return 1
    if flag in ("--redispatch", "--reload", "--confirm", "--abandon", "--weekly-update",
                "--weekly-housekeeping"):  # fmt: skip
        setattr(launch, flag[2:].replace("-", "_"), True)
        return 1
    if flag == "--model":
        _model(launch, args)
    elif flag == "--proof-for" and not launch.proof_for:
        launch.proof_for = _value(args)
        if not launch.proof_for:
            raise die("--proof-for needs a name, an empty owner would launch an ordinary session")
    elif flag in ("--handoff", "--note", "--managed-by", "--kind", "--resume"):
        setattr(launch, flag[2:].replace("-", "_"), _value(args))
    else:
        _issue(launch, flag, args)
    return 2


def parse(argv: list[str]) -> Launch:
    args = list(argv)
    positional = []
    while args and not args[0].startswith("--"):
        positional.append(args.pop(0))
    if len(positional) not in (2, 3):
        raise usage()
    repo_arg, plot, name = positional if len(positional) == 3 else ["", *positional]
    launch = Launch(plot, name, repo_arg)
    while args:
        if args[0] == "--":
            launch.extra = args[1:]
            break
        del args[: _option(launch, args)]
    return launch


def config_override(token: str, tail: list[str], index: int) -> str:
    if token in ("-c", "--config"):
        return tail[index + 1] if index + 1 < len(tail) else ""
    if token.startswith("--config="):
        return token[len("--config=") :]
    return token[2:].removeprefix("=") if token.startswith("-c") else ""


def check_model(launch: Launch) -> None:
    if not launch.model_set:
        return
    model = launch.model
    control = any(ord(c) < 32 or 127 <= ord(c) <= 159 for c in model)
    if not model.strip() or model.startswith("-") or control:
        raise plain(
            "--model requires a nonempty value without option prefixes or control characters"
        )
    if selector(launch.tool, launch.extra, "model"):
        raise plain("--model conflicts with a model selector in the tool arguments")


def selector(tool: str, tokens: list[str], setting: str) -> list[str]:
    """The native tokens that select the model or the effort, empty when none do."""
    for index, token in enumerate(tokens):
        config = config_override(token, tokens, index) if tool == "codex" else ""
        if setting == "model":
            found = token == "--model" or token.startswith("--model=")
            found |= tool == "codex" and (token.startswith("-m") or bool(MODEL_KEY.match(config)))
        elif tool == "claude":
            found = token == "--effort" or token.startswith("--effort=")
        else:
            found = bool(EFFORT_KEY.match(config))
        if found:
            return tokens[index : index + 1 + (token in SPLIT_SELECTORS)]
    return []


def disable_only(config: str) -> bool:
    """A native connection may be disabled for an isolated test, never replaced or enabled."""
    if not MCP_KEY.match(config):
        return False
    try:
        parsed = tomllib.loads(config)
    except ValueError, TypeError:
        return False
    servers = parsed.get("mcp_servers", {})
    if set(parsed) != {"mcp_servers"} or len(servers) != 1:
        return False
    entry = next(iter(servers.values()))
    return isinstance(entry, dict) and set(entry) == {"enabled"} and entry["enabled"] is False


def _codex_refused(token: str, config: str) -> bool:
    refused = (
        token in ("resume", "fork")
        or token.split("=", 1)[0] in ("--worktree", "--remote")
        or token.startswith(("-C", "-p"))
        or token == "--dangerously-bypass-hook-trust"
        or token.startswith(("-a", "-s"))
        or token.split("=", 1)[0] in ACTION_FLAGS
        or token == "--approve-for-me"
    )
    key = re.split(r"[.=]", config, maxsplit=1)[0].strip().strip("\"'")
    return refused or key in PROTECTED and not disable_only(config)


def check_tool_arguments(launch: Launch) -> None:
    if launch.tool in ("opencode", "agy") and launch.extra:
        # Flags such as --auto, --session, --settings or -i replace owned session identity.
        pointer = ", see docs/agy.md" if launch.tool == "agy" else ""
        raise plain(
            "tool argument would override Slopmeister-owned configuration: "
            + launch.extra[0]
            + pointer
        )
    for index, token in enumerate(launch.extra):
        refused = token.split("=", 1)[0] in SOURCES
        if launch.tool == "claude":
            refused |= token.split("=", 1)[0] in CLAUDE_OWNED
            refused |= token.startswith(("-w", "-r", "-n")) or token == "-c"
            refused |= token.split("=", 1)[0] in CLAUDE_APPROVAL_FLAGS
        else:
            config = config_override(token, launch.extra, index)
            refused |= _codex_refused(token, config)
        if refused:
            raise plain("tool argument would override Slopmeister-owned configuration: " + token)


def _config_model(config: str) -> str | None:
    try:
        return tomllib.loads(config).get("model")
    except tomllib.TOMLDecodeError:
        key, separator, raw = config.partition("=")
        if not separator:
            raise plain("invalid issue-dispatch config override") from None
        return raw if key.strip() == "model" else None


def _selector(tool: str, args: list[str], index: int) -> str | None:
    arg = args[index]
    if arg in ("--model", "-m"):
        return args[index + 1] if index + 1 < len(args) else ""
    if arg.startswith("--model="):
        return arg.split("=", 1)[1]
    if tool == "codex" and arg.startswith("-m"):
        return arg[2:].removeprefix("=")
    config = arg in ("-c", "--config") or arg.startswith(("-c", "--config="))
    return _config_model(config_override(arg, args, index)) if tool == "codex" and config else None


def named_models(tool: str, tokens: list[str]) -> list[str]:
    values = (_selector(tool, tokens, index) for index in range(len(tokens)))
    found = [value for value in values if value is not None]
    if not all(isinstance(value, str) and value.strip() for value in found):
        raise plain("invalid native model selector")
    return found


def claim_model(launch: Launch) -> str:
    found = named_models(launch.tool, launch.extra)
    if len(found) > 1:
        raise plain("conflicting issue-dispatch model selectors")
    return found[0] if found else ""


def check_basics(launch: Launch) -> None:
    if launch.directory_requested and launch.repo_arg:
        raise die("--directory cannot be combined with a repository path")
    if not SESSION_NAME.fullmatch(launch.name):
        raise die(
            f"session name '{launch.name}' must match {SESSION_NAME.pattern}, "
            "it becomes the branch, the worktree or the directory, and the process identity"
        )
    if launch.tool not in ("claude", "codex", "opencode", "agy"):
        raise die(f"--tool must be claude, codex, opencode or agy, got '{launch.tool}'")
    if launch.tool == "agy" and (launch.weekly_update or launch.weekly_housekeeping):
        raise die("weekly sessions need Claude, not agy, see docs/agy.md")


def _uuid(text: str) -> bool:
    try:
        return str(uuid.UUID(text)) == text
    except ValueError:
        return False


def check_resume(launch: Launch) -> None:
    # It reopens the conversation a plain resume stopped, whose kickoff it already holds.
    # An explicit empty id is refused too, so it never falls back to an ordinary redispatch.
    if launch.resume is not None and not (launch.redispatch and launch.tool == "claude"):
        raise die("--resume requires --redispatch of a Claude worker")
    if launch.resume is not None and (launch.issue or launch.note or not _uuid(launch.resume)):
        raise die("--resume takes the stopped session id and excludes a kickoff source")


def check_sources(launch: Launch) -> None:
    if launch.issue and launch.note:
        raise die("--issue and --note are exclusive, a kickoff has one source")
    if launch.issue_id and not re.fullmatch(r"[1-9][0-9]*", launch.issue_id):
        raise die("issue identifier must be a positive integer")
    if launch.issue_id and launch.note:
        raise die("issue association and --note are exclusive")
    if launch.abandon and (launch.redispatch or not launch.handoff):
        raise die("--abandon requires --handoff and excludes --redispatch")
    if launch.abandon and launch.confirm_timeout is not None:
        raise die("--confirm-timeout cannot be combined with --abandon")
    if launch.handoff and not launch.abandon:
        raise die("--handoff requires --abandon")
    # Its auto-mode exception is Claude's, and a directory session cannot ship the batch.
    roles = launch.proof_for or launch.redispatch or launch.abandon
    weekly = launch.weekly_update or launch.weekly_housekeeping
    if weekly and (roles or launch.tool != "claude" or launch.directory):
        raise die(
            "a weekly update session is a Claude worker in a repository, declared at first "
            "dispatch, redispatch keeps it"
        )
    if launch.weekly_update and launch.weekly_housekeeping:
        raise die("--weekly-update and --weekly-housekeeping are exclusive, one weekly role")
    check_resume(launch)


def _mode_extras(launch: Launch) -> bool:
    return any((
        launch.redispatch, launch.abandon, launch.weekly_update, launch.weekly_housekeeping,
        launch.proof_for, launch.managed_by, launch.issue_id, launch.note, launch.handoff,
        launch.model_set, launch.kind, launch.tier, launch.repositories, launch.push_branches,
        launch.extra, launch.tool_set, launch.tool != "claude", launch.resume is not None,
    ))  # fmt: skip


def check_reload(launch: Launch) -> None:
    if _mode_extras(launch) or launch.confirm or launch.confirm_timeout is not None:
        raise die(
            "--reload takes only the repository path, plot and name, the session keeps its "
            "launch role"
        )


def check_confirm(launch: Launch) -> None:
    if _mode_extras(launch) or launch.reload:
        raise die(
            "--confirm takes only the repository path, plot, name, optional --directory and "
            "optional --confirm-timeout"
        )


def check_proof(launch: Launch) -> None:
    if launch.managed_by and (launch.abandon or launch.proof_for):
        raise die(
            "a managed worker is a plain worker, --managed-by excludes --abandon and --proof-for"
        )
    # Only an Orca bot manages a worker; an optional paired environment prefix names another host.
    if launch.managed_by and not prompt_record.parse_route(launch.managed_by, allow_display=True):
        raise die(
            f"--managed-by '{launch.managed_by}' must match bot:<name-or-id>, optionally after a "
            "paired Orca environment other than local or bot and a colon"
        )
    if not launch.proof_for:
        return
    if launch.redispatch or launch.abandon or launch.issue_id:
        raise die(
            "a proof session is declared at first dispatch and claims no issue or worker group"
        )
    if not SESSION_NAME.fullmatch(launch.proof_for):
        raise die(f"--proof-for '{launch.proof_for}' must match {SESSION_NAME.pattern}")
    if launch.tool == "opencode":
        raise die("a proof session needs Claude or Codex native approval, not OpenCode")
    if launch.tool == "agy":
        raise die("a proof session needs Claude or Codex native approval, not agy, see docs/agy.md")
