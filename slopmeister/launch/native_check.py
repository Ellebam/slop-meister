"""Start the delivered native write tools in the installed client before the tab opens.

A client update can change how it loads settings or starts tool servers. Starting them through
the client's own integration protocol, without a model call, finds that before a worker does.
"""

from __future__ import annotations

from contextlib import suppress
import errno
import json
import os
import selectors
import shlex
import signal
import subprocess
import time
import tomllib

from slopmeister.launch import command
from slopmeister.launch.model import Launch, die

WAIT = 60
EXIT_WAIT = 5
EXIT_POLL = 0.05
CHUNK = 65536
MAX_FRAME_BYTES = 1024 * 1024
PAUSE = 1
CLIENT_NAME = {"name": "slopmeister-preflight", "version": "1"}
KEPT = ", the earlier session keeps running"
CLAUDE_STREAM = ["--input-format", "stream-json", "--output-format", "stream-json", "--verbose"]


class Refused(Exception):
    """The client answered, or stopped answering, without starting the write tools."""


class Client:
    """One client process spoken to in JSON lines until a shared deadline."""

    def __init__(self, argv: list[str], launch: Launch) -> None:
        self.deadline = time.monotonic() + WAIT
        self.process = subprocess.Popen(
            argv,
            cwd=launch.wt,
            env=_environment(launch),
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
            start_new_session=True,
        )
        try:
            self.poll = selectors.DefaultSelector()
            assert self.process.stdout is not None
            self.poll.register(self.process.stdout, selectors.EVENT_READ)
        except BaseException:
            self.stop(0)
            raise
        self.pending = b""

    def send(self, message: dict) -> None:
        assert self.process.stdin is not None
        self.process.stdin.write((json.dumps(message) + "\n").encode())
        self.process.stdin.flush()

    def ask(self, message: dict, matches) -> dict:
        assert self.process.stdout is not None
        self.send(message)
        # One read can carry several lines, so lines are split here rather than by a buffered
        # reader whose leftovers the selector cannot see.
        while (left := self.deadline - time.monotonic()) > 0:
            line, newline, rest = self.pending.partition(b"\n")
            if newline:
                self.pending = rest
                try:
                    answer = json.loads(line)
                except ValueError, RecursionError:
                    raise Refused("invalid native-client reply") from None
                if not isinstance(answer, dict):
                    raise Refused("invalid native-client reply")
                if matches(answer):
                    return answer
                continue
            if not self.poll.select(left):
                continue
            chunk = os.read(self.process.stdout.fileno(), CHUNK)
            if not chunk:
                raise Refused("the client exited")
            self.pending += chunk
            if len(self.pending) > MAX_FRAME_BYTES:
                raise Refused("native-client frame exceeds the size limit")
        raise Refused(f"no answer within {WAIT} seconds")

    def close(self) -> None:
        self.poll.close()
        assert self.process.stdin is not None
        with suppress(OSError):
            self.process.stdin.close()
        self.stop(EXIT_WAIT)

    def stop(self, grace: float) -> None:
        """The tool servers the client started share its process group. They are stopped while
        the unreaped leader still holds the group's ID, so the signal reaches no reused one."""
        pid, end = self.process.pid, time.monotonic() + grace
        flags = os.WEXITED | os.WNOHANG | os.WNOWAIT
        while time.monotonic() < end and os.waitid(os.P_PID, pid, flags) is None:
            time.sleep(EXIT_POLL)
        try:
            os.killpg(pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        except PermissionError as error:
            # macOS can return EPERM when only the unreaped leader remains.
            if error.errno != errno.EPERM or os.waitid(os.P_PID, pid, flags) is None:
                raise
        self.process.wait()


def _environment(launch: Launch) -> dict[str, str]:
    # Orca status hooks would report this check as a session of the launching terminal.
    env = {key: value for key, value in os.environ.items() if not key.startswith("ORCA_")}
    if launch.tool == "codex":
        env["CODEX_HOME"] = str(launch.codex_home)
    elif launch.claude_root:
        env["CLAUDE_CONFIG_DIR"] = str(launch.claude_root)
    else:
        env.pop("CLAUDE_CONFIG_DIR", None)
    return env


def writers(launch: Launch) -> list[str]:
    codex = launch.wt / ".codex/config.toml"
    claude = launch.wt / ".claude/service-actions/mcp.json"
    if launch.tool == "codex" and codex.is_file():
        servers = tomllib.loads(codex.read_text()).get("mcp_servers", {})
        off = set(command.disabled(launch).values())
        # Only write tools are required, optional plot servers start with the session.
        return [name for name, row in servers.items() if row.get("required") and name not in off]
    if launch.tool == "claude" and claude.is_file():
        return list(json.loads(claude.read_text())["mcpServers"])
    return []


def _argv(launch: Launch) -> list[str]:
    """The worker's own approval, settings and tool-server arguments."""
    if launch.tool == "codex":
        settings = command._native_approvals(launch) + command.CODEX_ROOTS
        if not launch.unattended:
            settings = command.codex_mode(launch) + settings
            return [str(launch.codex_bin), "app-server", *shlex.split(settings)]
        # The app server rejects the bypass flag after its name, but the write tools require it in
        # the client's own arguments, so it goes before the subcommand.
        bypass = command.CODEX_BYPASS.strip()
        return [str(launch.codex_bin), bypass, "app-server", *shlex.split(settings)]
    return [
        launch.claude_bin,
        "-p",
        "--strict-mcp-config",
        "--mcp-config",
        str(launch.wt / ".claude/service-actions/mcp.json"),
        "--setting-sources",
        "user,project",
        "--settings",
        str(launch.wt / ".claude/access-settings.json"),
        *(command.SKIP if launch.unattended else command.CLAUDE_ASK).split(),
        *CLAUDE_STREAM,
        "--no-session-persistence",
    ]


def _codex(client: Client) -> None:
    """Thread start fails when a required tool server does not start."""
    steps = [
        ("initialize", {"clientInfo": CLIENT_NAME}),
        ("account/read", {"refreshToken": False}),
        # The client process already runs in the workspace. An explicit cwd here would mark that
        # folder trusted in the operator's Codex store.
        ("thread/start", {"ephemeral": True}),
    ]
    for identity, (method, params) in enumerate(steps, 1):
        message = {"id": identity, "method": method, "params": params}
        reply = client.ask(message, lambda answer, wanted=identity: answer.get("id") == wanted)
        if "result" not in reply:
            # The reply can carry account details, so only the failed step is reported.
            raise Refused(f"{method} failed")
        if method == "initialize":
            client.send({"method": "initialized"})


def _control(client: Client, subtype: str) -> dict:
    identity = str(time.monotonic_ns())
    message = {"type": "control_request", "request_id": identity, "request": {"subtype": subtype}}
    reply = client.ask(
        message,
        lambda answer: (
            answer.get("type") == "control_response"
            and isinstance(answer.get("response"), dict)
            and answer["response"].get("request_id") == identity
        ),
    )["response"]
    if reply.get("subtype") != "success":
        raise Refused(f"{subtype} failed")
    result = reply.get("response") or {}
    if not isinstance(result, dict):
        raise Refused("invalid native control reply")
    return result


def _claude(names: list[str], client: Client) -> None:
    _control(client, "initialize")
    while True:
        listed = _control(client, "mcp_status").get("mcpServers", [])
        if not isinstance(listed, list) or not all(isinstance(row, dict) for row in listed):
            raise Refused("invalid native status reply")
        status = {server["name"]: server["status"] for server in listed}
        states = {name: status.get(name, "missing") for name in names}
        known = ("connected", "pending", "failed", "disabled", "missing")
        if any(value not in known for value in states.values()):
            raise Refused("unrecognized native status")
        if "pending" not in states.values():
            break
        time.sleep(PAUSE)
    if set(states.values()) != {"connected"}:
        raise Refused(", ".join(f"{name} {state}" for name, state in states.items()))


def _start(launch: Launch, names: list[str]) -> None:
    client = Client(_argv(launch), launch)
    try:
        if launch.tool == "codex":
            _codex(client)
        else:
            _claude(names, client)
    finally:
        client.close()


def _version(launch: Launch) -> str:
    binary = str(launch.codex_bin) if launch.tool == "codex" else launch.claude_bin
    try:
        found = subprocess.run([binary, "--version"], capture_output=True, text=True, timeout=10)
    except OSError, subprocess.TimeoutExpired:
        return f"an unreadable {launch.tool} version"
    return found.stdout.strip().splitlines()[0] if found.stdout.strip() else launch.tool


def check(launch: Launch) -> None:
    """Fail closed, a worker without its write tools silently loses a capability it relies on."""
    names = writers(launch)
    if not names:
        return
    try:
        _start(launch, names)
    except (Refused, OSError, ValueError, KeyError, TypeError) as error:
        raise die(
            f"native write tools {', '.join(names)} cannot start on {_version(launch)}: {error}. "
            f"Nothing opened{KEPT if launch.redispatch else ''}. "
            "Report it, and once fixed retry the same name with --redispatch"
        ) from None
    print(f"plot-session: native write tools {', '.join(names)} started in a preflight")
