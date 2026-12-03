"""Drive the installed signal through an interactive Claude permission prompt."""

from contextlib import contextmanager
import errno
import fcntl
import json
import os
from pathlib import Path
import pty
import re
import select
import shlex
import struct
import subprocess
import sys
import termios
import time

import pytest

from slopmeister.workstation import install, manifest
from tests.integration.install.installer_helpers import prepared
from tests.support.native_clients import client_command, shell_call
from tests.support.standin import DONE, capture_server, tool_results

TERMINAL_FORMATTING = re.compile(rb"\x1b\[[0-?]*[ -/]*[@-~]")
PERMISSION_MENU = re.compile(rb"Do\s+you\s+want\s+to\s+proceed\?.*\bYes\b.*\bNo\b", re.DOTALL)
INTERRUPTED = b"What should Claude do instead?"
LAUNCHER = ".local/bin/slopmeister-prompt"
STATES = ".local/state/slopmeister/prompt-signals"


def install_program(home, backups):
    for entry in manifest.COMMON:
        if entry.destination == LAUNCHER or entry.destination.startswith(manifest.OP_LIBRARY + "/"):
            install._write(entry, home, backups)


def setup_client(root, port):
    setup = root / "prepared"
    setup.mkdir()
    workspace = prepared(setup).workspace
    client = client_command("claude", root, port)
    config = Path(client.env["CLAUDE_CONFIG_DIR"])
    home = Path(client.env["HOME"])
    install_program(home, root / "backups")
    onboarding = {
        "hasCompletedOnboarding": True,
        "theme": "dark",
        "projects": {str(workspace): {"hasTrustDialogAccepted": True}},
        "customApiKeyResponses": {"approved": ["stand-in"], "rejected": []},
    }
    for target in (config / ".claude.json", home / ".claude.json"):
        target.write_text(json.dumps(onboarding))
    (config / "settings.json").write_text(json.dumps({"permissions": {"ask": ["Bash"]}}))
    settings = workspace / ".claude/access-settings.json"
    return client, workspace, settings


class Terminal:
    def __init__(self, process, descriptor):
        self.process = process
        self.descriptor = descriptor
        self.output = bytearray()

    def send(self, keys):
        os.write(self.descriptor, keys)

    def read(self):
        try:
            self.output.extend(os.read(self.descriptor, 65536))
        except OSError as error:
            if error.errno != errno.EIO:
                raise

    def permission_prompt_visible(self):
        # The footer can disappear when Claude wraps a long command.
        screen = TERMINAL_FORMATTING.sub(b" ", self.output)
        return PERMISSION_MENU.search(screen) is not None

    def until(self, condition, seconds, description):
        deadline = time.monotonic() + seconds
        while time.monotonic() < deadline:
            assert self.process.poll() is None, bytes(self.output[-2000:])
            if select.select([self.descriptor], [], [], 0.05)[0]:
                self.read()
            result = condition()
            if result:
                return result
        pytest.fail(f"timeout waiting for {description}\n{bytes(self.output[-2000:])!r}")


@contextmanager
def interactive(client, workspace, settings):
    master, slave = pty.openpty()
    fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", 35, 110, 0, 0))
    args = [
        client.argv[0], "--permission-mode", "default", "--tools", "Bash", "--strict-mcp-config",
        "--setting-sources", "user,project", "--settings", str(settings),
    ]  # fmt: skip
    env = client.env | {"TERM": "xterm-256color"}
    if prefix := os.environ.get("PYTHONPYCACHEPREFIX"):
        env["PYTHONPYCACHEPREFIX"] = prefix
    process = subprocess.Popen(
        args, cwd=workspace, env=env,
        stdin=slave, stdout=slave, stderr=slave, start_new_session=True,
    )  # fmt: skip
    os.close(slave)
    terminal = Terminal(process, master)
    try:
        terminal.until(lambda: b"Claude Code" in terminal.output, 10, "Claude startup")
        yield terminal
    finally:
        os.close(master)
        if process.poll() is None:
            process.terminate()
        process.wait(timeout=5)


def signal(directory, state):
    for path in directory.glob("claude-*.json"):
        value = json.loads(path.read_bytes())
        if value["state"] == state:
            return path, value
    return None


@contextmanager
def request_permission(root, command="printf proof"):
    server = capture_server(root / "requests", "claude", [shell_call("claude", command)])
    try:
        client, workspace, settings = setup_client(root, server.server_port)
        states = Path(client.env["HOME"]) / STATES
        with interactive(client, workspace, settings) as terminal:
            terminal.send(b"Go.\r")
            terminal.until(terminal.permission_prompt_visible, 10, "visible permission prompt")
            path, waiting = terminal.until(lambda: signal(states, "waiting"), 12, "waiting signal")
            assert server.requests
            yield terminal, server, path, waiting
    finally:
        server.shutdown()
        server.server_close()


@pytest.mark.xdist_group("native-standin")
def test_claude_escape_clears_signal(tmp_path):
    with request_permission(tmp_path) as (terminal, server, path, waiting):
        hold = time.monotonic() + 2

        def still_waiting():
            assert signal(path.parent, "waiting") == (path, waiting)
            return time.monotonic() >= hold

        terminal.until(still_waiting, 3, "open prompt retains its wait")
        escaped = time.monotonic()
        terminal.send(b"\x1b")
        cleared, value = terminal.until(
            lambda: INTERRUPTED in terminal.output and signal(path.parent, "clear"),
            5,
            "dismissed prompt and clear signal without further input",
        )
        assert path == cleared and value["session_id"] == waiting["session_id"]
        assert value["since"] > waiting["since"]
        assert not tool_results(server.requests[-1])
        elapsed = time.monotonic() - escaped
        print(f"Claude permission signal waiting -> clear after Escape in {elapsed:.2f}s")


@pytest.mark.xdist_group("native-standin")
def test_claude_no_clears_signal_without_running_tool(tmp_path):
    marker = tmp_path / "ran"
    with request_permission(tmp_path, f"touch {shlex.quote(str(marker))}") as observation:
        terminal, server, path, _ = observation
        terminal.send(b"\x1b[B\r")
        terminal.until(lambda: signal(path.parent, "clear"), 5, "clear after selecting No")
        assert not marker.exists()
        assert not tool_results(server.requests[-1])
        print("Claude No cleared the observed permission wait without executing the tool")


@pytest.mark.xdist_group("native-standin")
@pytest.mark.parametrize("interrupt", [False, True], ids=["completion", "interrupt"])
def test_claude_approval_clears_when_the_tool_stops(tmp_path, interrupt):
    marker = tmp_path / "started"
    command = shlex.join([
        sys.executable, "-c",
        "from pathlib import Path; import sys, time; "
        "Path(sys.argv[1]).touch(); time.sleep(int(sys.argv[2]))",
        str(marker), "30" if interrupt else "2",
    ])  # fmt: skip
    with request_permission(tmp_path, command) as (terminal, server, path, waiting):
        terminal.send(b"\r")
        terminal.until(marker.exists, 5, "approved tool started")
        assert signal(path.parent, "waiting") == (path, waiting)
        if interrupt:
            terminal.send(b"\x1b")
            terminal.until(lambda: INTERRUPTED in terminal.output, 5, "visible tool interruption")
            terminal.until(lambda: signal(path.parent, "clear"), 5, "clear after tool interruption")
            assert not tool_results(server.requests[-1])
            print("Claude interruption cleared the wait while Claude stayed open")
            return
        terminal.until(lambda: signal(path.parent, "clear"), 5, "clear after the tool result")
        terminal.until(lambda: tool_results(server.requests[-1]), 5, "model received tool result")
        terminal.until(lambda: DONE.encode() in terminal.output, 5, "completed assistant turn")
        print("Claude approval retained waiting during the tool and cleared after its result")


@pytest.mark.xdist_group("native-standin")
def test_claude_exit_clears_wait_even_without_a_hook(tmp_path):
    with request_permission(tmp_path) as (terminal, _, path, _):
        terminal.process.kill()
        terminal.process.wait(timeout=5)
        deadline = time.monotonic() + 5
        while time.monotonic() < deadline and not signal(path.parent, "clear"):
            time.sleep(0.05)
        assert signal(path.parent, "clear"), "reader did not clear after its Claude process exited"
        print("Detached reader cleared the observed wait after its Claude process exited")
