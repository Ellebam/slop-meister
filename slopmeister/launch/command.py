"""Build the launch line and the command file the new tab runs."""

from __future__ import annotations

from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import re
import sys

from slopmeister import paths
from slopmeister.errors import SlopmeisterError
from slopmeister.launch import terminal
from slopmeister.launch.model import BROKER_MARK, INBOX_NOTICE, NOTICE_VARIABLE, Launch, shq
from slopmeister.removal import SCRATCH
from slopmeister.session import prompt_record

RUN = r"run_[A-Za-z0-9_-]{1,128}"
RUN_FILE_LIMIT = 200
# A plot with target.unattended = true starts its sessions in bypass mode, every other session
# asks before commands its rules do not name.
CODEX_BYPASS = " --dangerously-bypass-approvals-and-sandbox"
SKIP = "--dangerously-skip-permissions"
CLAUDE_ASK = "--permission-mode auto"
CODEX_APPROVAL = " -c 'approval_policy=\"on-request\"' -c 'approvals_reviewer=\"auto_review\"'"
# The session's op starts the real op, which reaches 1Password and Home Assistant over the
# network. The Mac's sandbox gets network access for it, Linux runs without the sandbox.
CODEX_SANDBOX = {
    "linux": " -c 'sandbox_mode=\"danger-full-access\"'",
    "darwin": " -c 'sandbox_workspace_write.network_access=true'",
}
CODEX_ROOTS = (
    " -c 'project_root_markers=[\"AGENTS.md\"]' -c 'project_doc_fallback_filenames=[]'"
    " -c 'project_doc_max_bytes=65536'"
)


def _validate_terminal_list(listed: dict | None, handle: str) -> None:
    if not isinstance(listed, dict):
        raise SlopmeisterError("incomplete terminal discovery")
    rows = listed.get("terminals")
    if listed.get("truncated") is not False or not isinstance(rows, list):
        raise SlopmeisterError("incomplete terminal discovery")
    matches = [row for row in rows if isinstance(row, dict) and row.get("handle") == handle]
    if len(matches) != 1:
        raise SlopmeisterError("inherited terminal is not uniquely live")


def _mailbox_id(run: object, handle: str, objective: str) -> str:
    if not isinstance(run, dict) or not isinstance(run.get("id"), str):
        raise SlopmeisterError("unsupported inbox binding")
    if not re.fullmatch(RUN, run["id"]):
        raise SlopmeisterError("unsupported inbox identity")
    if run.get("coordinator_handle") != handle or run.get("legacy") != 0:
        raise SlopmeisterError("inbox does not belong to the inherited terminal")
    if run.get("objective") != objective:
        raise SlopmeisterError("existing inbox belongs to another task")
    return run["id"]


def saved_run(saved: Path) -> str | None:
    try:
        descriptor = os.open(saved, os.O_RDONLY | os.O_NOFOLLOW)
    except FileNotFoundError:
        return None
    with os.fdopen(descriptor) as stream:
        identity = stream.read(RUN_FILE_LIMIT).strip()
    if not re.fullmatch(RUN, identity):
        raise SlopmeisterError("saved inbox identity is unreadable")
    return identity


def _save_run(saved: Path, identity: str) -> None:
    saved.unlink(missing_ok=True)
    flags = os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW
    with os.fdopen(os.open(saved, flags, 0o600), "w") as stream:
        stream.write(identity + "\n")


def _current_run(handle: str) -> tuple[dict, tuple[str, ...]]:
    # Newer Orca prints the binding's owner only with --full, older Orca refuses the flag.
    full: tuple[str, ...] = ("--full",)
    lookup = ("orchestration", "run-current", "--from", handle)
    try:
        current = terminal.orca(*lookup, *full, checked=True)
    except SlopmeisterError as error:
        if str(error) != "invalid_argument":
            raise
        full = ()
        current = terminal.orca(*lookup, checked=True)
    return current or {}, full


def _run(
    handle: str,
    objective: str,
    previous: str | None,
    looked_up: tuple[dict, tuple[str, ...]] | None = None,
) -> object:
    """The terminal's own Run, else the saved one of its predecessor, else a new one."""
    current, full = _current_run(handle) if looked_up is None else looked_up
    if "run" not in current:
        raise SlopmeisterError("unsupported inbox lookup")
    if current["run"] is not None:
        return current["run"]
    if previous:
        change = ("run-use", "--id", previous, "--from", handle)
        try:
            return (terminal.orca("orchestration", *change, *full, checked=True) or {}).get("run")
        except SlopmeisterError as error:
            # Only an inbox that Orca no longer has is replaced, any other may still hold mail.
            if str(error) != "run_not_found":
                raise
    change = ("run-create", "--from", handle, "--objective", objective)
    created = terminal.orca("orchestration", *change, *full, checked=True)
    return created.get("run") if isinstance(created, dict) else None


def initialize_mailbox(workspace: Path, saved: Path | None = None, adopt: bool = False) -> str:
    """The native terminal owns setup, before a model can omit the inbox instruction. The
    returned notice reaches the model's first prompt, because the pane's output is hidden."""
    try:
        # Senders keep the address of the replaced session, so a redispatch takes over its Run.
        previous = saved_run(saved) if saved and adopt else None
        if saved and not adopt:
            saved.unlink(missing_ok=True)
        handle = os.environ.get("ORCA_TERMINAL_HANDLE", "")
        if not re.fullmatch(r"term_[A-Za-z0-9_-]{1,128}", handle):
            raise SlopmeisterError("no inherited Orca terminal identity")
        with ThreadPoolExecutor(max_workers=2) as pool:
            list_future = pool.submit(terminal.orca, "terminal", "list", checked=True)
            run_future = pool.submit(_current_run, handle)
            _validate_terminal_list(list_future.result(), handle)
            looked_up = run_future.result()
        identity = _mailbox_id(
            _run(handle, workspace.name, previous, looked_up), handle, workspace.name
        )
        if saved:
            _save_run(saved, identity)
        print(f"task inbox ready: {identity}", file=sys.stderr)
        return ""
    except (SlopmeisterError, OSError) as error:
        print(f"task inbox unavailable: {error}", file=sys.stderr)
        return INBOX_NOTICE


def mailbox_line(workspace: Path, saved: Path | None = None, adopt: bool = False) -> str:
    """Run setup inside the new pane, never under the launching agent's identity. The unexported
    variable carries the failure notice into the prompt and nowhere else."""
    module = (sys.executable, "-E", "-s", "-m", "slopmeister.launch.command", str(workspace))
    args = (*module, *([str(saved)] if saved else []), *(["adopt"] * adopt))
    run = f"cd {shq(str(paths.ROOT))} && " + " ".join(shq(value) for value in args)
    return f'{NOTICE_VARIABLE}="$({run})"'


def _tail(launch: Launch) -> str:
    model = f" --model {shq(launch.model)}" if launch.model_set else ""
    return model + "".join(" " + shq(arg) for arg in launch.extra)


def _inline(value: object) -> str:
    """JSON spells the delivered strings, lists, booleans and integers as valid TOML, as long as
    characters outside the basic plane stay literal rather than JSON surrogate escapes."""
    if isinstance(value, dict):
        items = (f"{json.dumps(key, ensure_ascii=False)}={_inline(v)}" for key, v in value.items())
        return "{" + ", ".join(items) + "}"
    return json.dumps(value, ensure_ascii=False)


def native_pins(config: Path) -> list[str]:
    """Pin each delivered write server whole, because a client that reloads its settings without
    the project layer reads a lone approval key as a server without a command. Optional plot
    servers carry no approval key, and the write servers refuse a client that pins them."""
    if not config.is_file():
        return []
    import tomllib

    servers = tomllib.loads(config.read_text()).get("mcp_servers", {})
    return [
        f"mcp_servers.{name}={_inline(server)}"
        for name, server in servers.items()
        if server.get("required")
    ]


def disabled(launch: Launch) -> dict[str, str]:
    """Each accepted disable-only server setting, with the server it names."""
    import tomllib

    from slopmeister.launch import arguments

    found = {}
    for index, token in enumerate(launch.extra if launch.tool == "codex" else []):
        value = arguments.config_override(token, launch.extra, index)
        if value and arguments.disable_only(value):
            found[value] = next(iter(tomllib.loads(value)["mcp_servers"]))
    return found


def _native_approvals(launch: Launch) -> str:
    pins = native_pins(launch.wt / ".codex/config.toml")
    # A whole-server pin enables its server again, so an accepted disable follows the pins.
    return "".join(" -c " + shq(value) for value in [*pins, *disabled(launch)])


def codex_mode(launch: Launch) -> str:
    """The approval and sandbox options of a Codex session or its native check."""
    if launch.unattended:
        return CODEX_BYPASS
    return CODEX_APPROVAL + CODEX_SANDBOX[paths.platform()]


def _claude_mcp(launch: Launch) -> str:
    files = (launch.wt / ".claude/service-actions/mcp.json", launch.wt / ".claude/plot-mcp.json")
    configs = [shq(str(path)) for path in files if path.is_file()]
    return " --mcp-config " + " ".join(configs) if configs else ""


def _prompt_route(launch: Launch) -> str:
    """The route is always set, empty without one, so a worker never keeps the route of the shell
    that starts or resumes it."""

    return f" {prompt_record.ROUTE_VARIABLE}={shq(_route(launch))}"


def _route(launch: Launch) -> str:
    """A managed worker's permission hook waits for its manager only where a prompt would wait for
    a person, because Codex runs the hook before its automatic reviewer."""
    if not launch.manager_run:
        return ""
    if launch.tool == "codex":
        from slopmeister.launch import arguments

        reviewers = [
            value.partition("=")[2].strip(" '\"")
            for index, token in enumerate(launch.extra)
            if (value := arguments.config_override(token, launch.extra, index))
            and value.partition("=")[0].strip(" '\"") == "approvals_reviewer"
        ]
        if reviewers[-1:] != ["user"]:
            return ""
    return launch.manager_run


def session_marker(launch: Launch) -> str:
    """The variables that tie the worker to its workspace, secret route and prompt route."""
    wt = shq(str(launch.wt))
    scratch = shq(str(launch.wt / SCRATCH))
    marker = f"{BROKER_MARK} SLOPMEISTER_SESSION_WORKSPACE={wt} TMPDIR={scratch}"
    return marker + _prompt_route(launch)


def line(launch: Launch) -> str:
    """Extra arguments land before a non-variadic separator so no option swallows the kickoff."""
    prompt = f'-- "$(cat {shq(str(launch.kickoff_file))})${{{NOTICE_VARIABLE}}}"'
    session = f"--session-id {launch.session_id}"
    if launch.resume:
        prompt, session = (
            f'-- {shq(launch.kickoff)}"${{{NOTICE_VARIABLE}}}"',
            f"--resume {launch.resume}",
        )
    wt = shq(str(launch.wt))
    marker = session_marker(launch)
    if launch.tool == "opencode":
        from slopmeister.opencode import launch as opencode

        return opencode.line(launch)
    if launch.tool == "agy":
        from slopmeister.agy import launch as agy

        return agy.line(launch)
    if launch.tool == "claude":
        mcp = _claude_mcp(launch)
        env = f"env -u CLAUDE_CONFIG_DIR -u {paths.CLAUDE_INJECTED}"
        if launch.claude_root:
            root = shq(str(launch.claude_root))
            env = f"env -u {paths.CLAUDE_INJECTED} CLAUDE_CONFIG_DIR={root}"
            if launch.claude_switched:
                # Orca's mark, so a start inside the worker follows a later switch.
                env = f"env CLAUDE_CONFIG_DIR={root} {paths.CLAUDE_INJECTED}={root}"
        if launch.claude_pointer:
            # Orca's terminal carries its own pointer, so a start inside the worker would read
            # another selection than the override that chose this store.
            env += f" ORCA_CLAUDE_PROFILE_POINTER={shq(str(launch.claude_pointer))}"
        return (
            f"cd {wt} && {env} {marker} {shq(launch.claude_bin)} "
            f"--remote-control={launch.name} -n {launch.name} {session} "
            f"--strict-mcp-config{mcp} "
            f"--append-system-prompt-file {shq(str(launch.wt / 'CLAUDE.md'))} "
            "--setting-sources user,project "
            f"--settings {shq(str(launch.wt / '.claude/access-settings.json'))}"
            f"{_tail(launch)} {SKIP if launch.unattended else CLAUDE_ASK} {prompt}"
        )
    # Orca may carry its own CODEX_HOME, while the worker must use its saved store.
    env = f"env CODEX_HOME={shq(str(launch.codex_home))} {marker} "
    return (
        f"cd {wt} && {env}{shq(str(launch.codex_bin))} --no-daemon{codex_mode(launch)}"
        f"{_tail(launch)}{_native_approvals(launch)}"
        f"{CODEX_ROOTS} -C {wt} {prompt}"
    )


def write(launch: Launch) -> None:
    """The first && of the launch line becomes the exec."""
    first, rest = launch.line.split(" && ", 1)
    if not launch.redispatch:
        # The pane may never start, and a later redispatch must not find an earlier session's Run.
        launch.run_file.unlink(missing_ok=True)
    mailbox = mailbox_line(launch.wt, launch.run_file, launch.redispatch)
    # The worker starts in Orca's environment, so it must search the vault this launch granted.
    vault, name = launch.vault, paths.VAULT_VARIABLE
    export = f"export {name}={shq(str(vault))}" if vault else f"unset {name}"
    lines = ["#!/bin/zsh -l", mailbox, export, f"{first} && exec {rest}"]
    descriptor = os.open(launch.command_file, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    with os.fdopen(descriptor, "w") as stream:
        stream.write("\n".join(lines) + "\n")
    os.chmod(launch.command_file, 0o700)


if __name__ == "__main__":
    print(initialize_mailbox(*map(Path, sys.argv[1:3]), adopt=sys.argv[3:] == ["adopt"]), end="")
