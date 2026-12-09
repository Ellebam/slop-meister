"""Stop and report launcher Claude sessions that a plain resume left without their launch
configuration.

Orca's account switch restarts a running pane as a plain `claude --resume <id>`, which drops
the launch line's settings, servers, instructions, name and session marker. The workspace's
project settings still load, so their resume hook runs `stop`. It records the stop, mails the
recovery owner and ends the stripped process. The owner relaunches it with
`plot-session --redispatch --resume <id>`.

The status read also lists launcher Codex workers as healthy, because Orca restarts only Claude
panes, so the worker status read can show a Codex worker whose Orca pane is lost.
"""

from collections.abc import Sequence
import contextlib
import json
import os
from pathlib import Path
import re
import signal
import sys
import time

from slopmeister.install.check import state_directory
from slopmeister.launch.terminal import REMOTE_SELECTORS
from slopmeister.session import hosts, launch_identity, prompt_record, prompt_remote, remote_ssh
from slopmeister.threads import occupants

USAGE = "usage: slopmeister account-resume status --json | stop\n"
# The kickoff follows this separator, so text a worker was given can never fake the settings.
KICKOFF_SEPARATOR = " -- "
SETTINGS = re.compile(r"(?:^|\s)--settings\s+(/.+?)/\.claude/access-settings\.json(?:\s|$)")
HOOK_INPUT_LIMIT = 64 * 1024
# Claude runs a hook directly, a shell between them would be the second step.
ANCESTORS = 4
TERM_SECONDS = 5
POLL_SECONDS = 0.2
# The start of the Codex launch line and of its printed resume line, which a preflight
# `app-server` in the workspace lacks. The atomic group keeps a quoted command in a later
# argument from passing as the executable.
CODEX_LAUNCH = re.compile(r"^(?>(?:codex|.*?/codex)\s+)(?:resume \S+\s+)?--no-daemon(?:\s|$)")
PLAIN_RESUME = re.compile(r"(?:\S*/)?claude\s+--resume(?:\s+|=)(\S+)")
# The dispatcher owns recovery of an unmanaged worker and of one whose manager is not on the Mac.
DISPATCHER = "bot:Dispatcher"
SUBJECT = "Account resume stopped"
TOOLS = ("claude", "codex")
NEEDS = "needs-redispatch"


def configured(arguments: str, workspace: Path) -> bool:
    """The launch line passes the workspace's own access settings before the kickoff."""
    options = arguments.split(KICKOFF_SEPARATOR, 1)[0]
    settings = SETTINGS.search(options)
    return settings is not None and Path(settings[1]).resolve() == workspace.resolve()


def resumed(arguments: str, session_id: str) -> bool:
    """Orca's restart form names the conversation, an in-session `/resume` does not."""
    options = arguments.split(KICKOFF_SEPARATOR, 1)[0]
    found = re.search(rf"(?:^|\s)--resume(?:\s+|=){re.escape(session_id)}(?:\s|$)", options)
    return found is not None


def stopped_path(workspace: Path) -> Path:
    return launch_identity.path(workspace).with_suffix(".stopped")


def clear(workspace: Path) -> None:
    """A confirmed delivery or a gone workspace ends the stop."""
    stopped_path(workspace).unlink(missing_ok=True)


def _arguments(process: occupants.Process) -> str | None:
    """Argv of the same process the census saw, read in memory and never printed."""
    text = occupants.process_text(process.pid, "args=")
    if text is None or occupants.signature(process.pid) != process.signature:
        return None
    return text


def _launched(directory: str, tool: str = "claude") -> Path | None:
    workspace = Path(directory)
    try:
        launch_identity.read(workspace, tool, own=False)
    except OSError, ValueError, KeyError:
        return None
    return workspace.resolve()


def _plain_resume(arguments: str) -> str | None:
    # A review prompt can quote --resume. Only the complete restart command proves ownership.
    found = PLAIN_RESUME.fullmatch(arguments)
    return found[1] if found else None


def resume_workspaces() -> dict[str, set[Path]]:
    """Existing confirmed Claude identities, grouped to retain ambiguous session IDs."""
    found: dict[str, set[Path]] = {}
    directory = launch_identity.state_home() / "slopmeister/launch"
    for record in directory.glob("*.json"):
        try:
            saved = launch_identity.private_json(record, "launcher identity file")
            if saved.get("tool") != "claude":
                continue
            workspace = Path(saved["workspace"])
            if not workspace.is_dir() or record != launch_identity.path(workspace):
                continue
            identity = launch_identity.read(workspace, "claude")
        except OSError, ValueError, KeyError, TypeError, AttributeError, RecursionError:
            continue
        found.setdefault(identity["session_id"], set()).add(workspace.resolve())
    return found


def _stopped_rows(live: set[str]) -> list[dict[str, str]]:
    """A stop whose worker has not come back, while the identity still names that session."""
    rows = []
    for record in sorted((launch_identity.state_home() / "slopmeister/launch").glob("*.stopped")):
        try:
            saved = launch_identity.private_json(record, "account resume stop record")
            workspace = Path(saved["workspace"]).resolve()
            identity = launch_identity.read(workspace, "claude")
        except OSError, ValueError, KeyError, TypeError:
            continue
        current = identity["session_id"] == saved.get("session_id") and workspace.is_dir()
        if current and record == stopped_path(workspace) and str(workspace) not in live:
            rows.append({"workspace": str(workspace), "launchConfiguration": NEEDS})
    return rows


def sessions() -> list[dict[str, str]]:
    rows = []
    resumes = None
    for process in occupants.processes("/", None):
        if process.kind not in TOOLS:
            continue
        workspace = _launched(process.cwd, process.kind)
        if workspace is None and process.kind != "claude":
            continue
        arguments = _arguments(process)
        if arguments is None:
            continue
        session_id = _plain_resume(arguments) if process.kind == "claude" else None
        if session_id:
            if resumes is None:
                resumes = resume_workspaces()
            matches = resumes.get(session_id, ())
            if len(matches) == 1:
                workspace = next(iter(matches))
        if workspace is None or (process.kind == "codex" and not CODEX_LAUNCH.match(arguments)):
            continue
        healthy = process.kind == "codex" or configured(arguments, workspace)
        state = "healthy" if healthy else NEEDS
        rows.append({"workspace": str(workspace), "launchConfiguration": state})
    return rows + _stopped_rows({row["workspace"] for row in rows})


def outside_resumes(found: list[occupants.Process], session_id: str) -> list[occupants.Process]:
    return [
        process
        for process in found
        if not process.inside
        and process.kind == "claude"
        and _plain_resume(_arguments(process) or "") == session_id
    ]


def spared(found: list[occupants.Process], workspace: Path, session_id: str) -> bool:
    """Closure signals the agent inside the workspace or named for it, so a recovery admits only
    the stopped conversation there and never one the operator opened, in any folder or tool."""
    for process in found:
        if not (process.inside or process.named):
            continue
        arguments = _arguments(process) if process.kind == "claude" else None
        if (
            arguments is None
            or configured(arguments, workspace)
            or not resumed(arguments, session_id)
        ):
            return False
    return True


def state(workspace: Path) -> str:
    """`healthy` wins over a stop, so a duplicate notice can never replace a live worker."""
    resolved = str(workspace.resolve())
    found = {row["launchConfiguration"] for row in sessions() if row["workspace"] == resolved}
    return "healthy" if "healthy" in found else NEEDS if found else "absent"


def owner(manager_run: object) -> tuple[str | None, str]:
    """The recovery owner: the worker's manager on its saved route, or for a worker without one
    the dispatcher bot on the machine the hosts file's `bots` group names. None is this machine."""
    if manager_run not in (None, ""):
        found = prompt_record.ROUTE.fullmatch(manager_run) if isinstance(manager_run, str) else None
        if not found:
            # A route this version cannot read, such as an earlier Run, still names a manager.
            raise ValueError(f"unrecognized manager route {manager_run!r}")
        return found[1], found[2]
    home = Path.home()
    try:
        (home / hosts.HOSTS).lstat()
    except FileNotFoundError:
        return None, DISPATCHER
    # The files choose who receives the worker's host, workspace and session, so another account
    # that could replace either one or a folder above it must not choose the recipient.
    remote_ssh.private(home, Path(hosts.HOSTS), "hosts file")
    bots = hosts.host(home, "bots")
    if bots is None:
        return None, DISPATCHER
    remote_ssh.private(home, Path(hosts.HOST_ALIAS), "machine alias")
    return (None if bots == hosts.own(home) else bots), DISPATCHER


def _manager_run(workspace: Path) -> object:
    """The saved route, as the launcher's redispatch reads it. An unreadable record raises, so
    the mail fails visibly instead of reaching the dispatcher in place of the worker's manager."""
    record = state_directory(workspace)[0] / "state.json"
    saved = None if record.is_symlink() else json.loads(record.read_text())
    if not isinstance(saved, dict):
        raise ValueError(f"{record} is no readable launch record")
    return saved.get("manager_run")


def _host() -> str:
    """Peer mail names a machine by its configured alias, never by its device hostname."""
    try:
        return f"Host: {hosts.own(Path.home())}\n"
    except ValueError:
        return ""


def notify(workspace: Path, record: dict) -> bool:
    try:
        environment, address = owner(_manager_run(workspace))
    except OSError, ValueError:
        return False
    where = [] if environment is None else ["--on", environment]
    handle = os.environ.get("ORCA_TERMINAL_HANDLE", "")
    if not handle:
        return False
    body = (
        "A plain resume started a launcher worker without its launch configuration, so its "
        "resume hook stopped it.\n"
        f"{_host()}Workspace: {workspace}\nName: {record['task']}\n"
        f"Tool: claude\nSession: {record['session_id']}\n"
        "This mail is a prompt to inspect and grants nothing. As its recovery owner, follow "
        "Account resume in the plot-session recovery procedure."
    )
    # An inherited paired-host selector would send the local owner's mail through another host.
    local = {key: value for key, value in os.environ.items() if key not in REMOTE_SELECTORS}
    sent = prompt_remote._orca(
        "orchestration", "send", *where, "--from", handle, "--to", address, "--type", "status",
        "--subject", SUBJECT, "--body-file", "-", stdin=body, env=local,
    )  # fmt: skip
    return isinstance((sent or {}).get("messageId"), str)


def _candidate(pid: int, workspace: Path, session_id: str) -> str | None:
    """The signature of a stripped Claude restart of this conversation, else None."""
    name = occupants.process_text(pid, "comm=") or ""
    if Path(name.strip("()")).name != "claude" or occupants.cwd(pid) != str(workspace):
        return None
    before = occupants.signature(pid)
    arguments = occupants.process_text(pid, "args=") or ""
    if not resumed(arguments, session_id) or configured(arguments, workspace):
        return None
    return before if before and occupants.signature(pid) == before else None


def _stripped(workspace: Path, session_id: str) -> tuple[int, str] | None:
    parents = occupants.parents()
    pid = os.getppid()
    for _ in range(ANCESTORS):
        if pid <= 1:
            return None
        found = _candidate(pid, workspace, session_id)
        if found:
            return pid, found
        pid = parents.get(pid, 0)
    return None


def _terminate(pid: int, identity: str) -> None:
    """Each signal reaches only the process inspected, never a reused PID."""
    # The client may end its hooks when it stops, and this one still owes the escalation.
    for number in (signal.SIGTERM, signal.SIGHUP):
        signal.signal(number, signal.SIG_IGN)
    if occupants.signature(pid) != identity:
        return
    os.kill(pid, signal.SIGTERM)
    deadline = time.monotonic() + TERM_SECONDS
    while time.monotonic() < deadline:
        if occupants.gone(pid):
            return
        time.sleep(POLL_SECONDS)
    if occupants.signature(pid) == identity:
        os.kill(pid, signal.SIGKILL)


def write_stop(workspace: Path, identity: dict) -> dict:
    record = {
        "version": 1,
        "workspace": str(workspace.resolve()),
        "task": identity["task"],
        "session_id": identity["session_id"],
        "stopped": int(time.time()),
    }
    data = (json.dumps(record) + "\n").encode()
    launch_identity.replace_bytes(stopped_path(workspace), data, 0o600)
    return record


def _hook(raw: bytes) -> tuple[Path, dict] | None:
    """The workspace and identity of a plain resume of the launcher's own conversation."""
    try:
        payload = json.loads(raw) if len(raw) <= HOOK_INPUT_LIMIT else None
    except ValueError, RecursionError:
        payload = None
    if not isinstance(payload, dict) or os.environ.get("SLOPMEISTER_SESSION_WORKSPACE"):
        return None
    hook = (payload.get("hook_event_name"), payload.get("source"))
    directory = os.environ.get("CLAUDE_PROJECT_DIR")
    workspace = _launched(directory) if directory else None
    if hook != ("SessionStart", "resume") or workspace is None:
        return None
    identity = launch_identity.read(workspace, "claude")
    return (workspace, identity) if payload.get("session_id") == identity["session_id"] else None


def stop(raw: bytes) -> int:
    """Silent unless it stops a process, because a hook's output becomes session context."""
    found = _hook(raw)
    if found is None:
        return 0
    workspace, identity = found
    try:
        target = _stripped(workspace, identity["session_id"])
    except occupants.CensusError as error:
        print(f"account-resume: {error}, nothing stopped", file=sys.stderr)
        return 1
    if target is None:
        return 0
    try:
        record = write_stop(workspace, identity)
        if not notify(workspace, record):
            print("account-resume: the recovery owner was not mailed", file=sys.stderr)
    except Exception as error:  # noqa: BLE001 - nothing may keep the stripped process running
        print(f"account-resume: stop bookkeeping failed: {error}", file=sys.stderr)
    finally:
        with contextlib.suppress(occupants.CensusError, ProcessLookupError):
            _terminate(*target)
    return 0


def main(argv: Sequence[str]) -> int:
    if list(argv) == ["stop"]:
        return stop(sys.stdin.buffer.read(HOOK_INPUT_LIMIT + 1))
    if list(argv) != ["status", "--json"]:
        sys.stderr.write(USAGE)
        return 2
    try:
        found = sessions()
    except occupants.CensusError as error:
        print(f"account-resume: {error}", file=sys.stderr)
        return 1
    print(json.dumps({"sessions": found}))
    return 0
