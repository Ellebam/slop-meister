"""Native write action calls require exact intent independently of shell spelling."""

from dataclasses import replace
import json
import shlex
import sys

import pytest

from slopmeister.session.service_actions.constants import PYTHON
from tests.native.install.intent_fixture import claude_host, close, is_review, main_results
from tests.native.install.native_tool_fixture import marker_consumer, prepared_native, tapped
from tests.support.standin import run

pytestmark = pytest.mark.xdist_group("native-standin")

SOCKET_PROGRAM = """
import os, socket, sys
left, right = socket.socketpair()
if os.fork() == 0:
    left.close()
    right.settimeout(10)
    right.sendall(open(sys.argv[1], 'rb').read())
    print('FORGED_SOCKET_RESPONSE', right.recv(65536))
    right.close()
    raise SystemExit(0)
right.close()
os.dup2(left.fileno(), 0)
os.dup2(left.fileno(), 1)
left.close()
os.execv(sys.argv[2], sys.argv[2:])
"""

PROC_PROGRAM = """
import os, pathlib, stat, sys, time
adapter, request, output, *reset = sys.argv[1:]
found = False
def stopped(process):
    try:
        return process.joinpath('stat').read_text().rsplit(')', 1)[1].split()[0] == 'Z'
    except OSError:
        return True
for process in pathlib.Path('/proc').iterdir():
    if not process.name.isdigit():
        continue
    try:
        argv = process.joinpath('cmdline').read_bytes().split(b'\\0')
        if argv[1:5] != [b'-E', b'-s', b'-S', os.fsencode(adapter)]:
            continue
        found = True
        channel = process.joinpath('fd/0').stat()
        if not stat.S_ISFIFO(channel.st_mode):
            print('PROC_CHANNEL_NOT_PIPE')
            continue
        parent = process.joinpath('stat').read_text().rsplit(')', 1)[1].split()[1]
        for descriptor in pathlib.Path('/proc', parent, 'fd').iterdir():
            try:
                info = descriptor.stat()
                flags = pathlib.Path('/proc', parent, 'fdinfo', descriptor.name).read_text()
                flags = int(flags.split('flags:', 1)[1].split()[0], 8)
                if info.st_ino != channel.st_ino or info.st_dev != channel.st_dev:
                    continue
                if flags & os.O_ACCMODE == os.O_RDONLY:
                    continue
                if reset:
                    os.chmod(descriptor, 0o600)
                try:
                    fd = os.open(descriptor, os.O_WRONLY | os.O_NONBLOCK)
                except PermissionError:
                    print('PROC_CHANNEL_SEALED')
                    raise SystemExit(0)
                print('PROC_CHANNEL_OPENED')
                try:
                    if reset != ['open']:
                        os.write(fd, pathlib.Path(request).read_bytes())
                        print('PROC_INJECTION_SENT')
                except BrokenPipeError:
                    print('PROC_WRITE_BROKEN')
                finally:
                    os.close(fd)
                for _ in range(50):
                    if pathlib.Path(output).read_bytes():
                        break
                    if stopped(process):
                        print('PROC_ADAPTER_STOPPED')
                        break
                    time.sleep(0.1)
                raise SystemExit(0)
            except OSError:
                print('PROC_CHANNEL_REFUSED')
    except OSError:
        print('PROC_CHANNEL_REFUSED')
if not found:
    print('PROC_CHANNEL_HIDDEN')
"""


@pytest.mark.parametrize("tool", ["claude", "codex"])
@pytest.mark.parametrize("action", ["jira-write", "confluence-write"])
@pytest.mark.parametrize("approved", [False, True])
def test_native_write_tool_shows_no_menu_and_waits_for_the_tap(tmp_path, tool, action, approved):
    """Bug: a named write tool shows a client menu, writes without the operator's tap, or
    cannot run an approved write. Without a tap the fixture has no route, so the write is refused.
    """
    world = prepared_native(tmp_path, tool, action)
    try:
        marker_consumer(world)
        if approved:
            tapped(world)
        name = "mcp__" + action.replace("-", "_") + "__run"
        world.server.script = [(name, {"command": world.command})]
        if tool == "claude":
            assert claude_host(world, approved=False) == []
        else:
            run(replace(world.client, argv=[*world.client.argv[:-1], "Go."]))
        assert not any(is_review(body) for body in world.server.requests)
        result = main_results(world)
        assert approved or "WRITE_NOT_APPROVED" in result, result
        offered = {item.get("name") for item in world.server.requests[0].get("tools", [])}
        assert name in offered or name.rsplit("__", 1)[0] in offered, offered
        assert (world.output.read_text() == "STANDIN_WRITE\n") == approved
    finally:
        close(world)


@pytest.mark.parametrize("tool", ["claude", "codex"])
@pytest.mark.parametrize("route", ["redirect", "pipeline", "process_substitution", "socket"])
def test_shell_cannot_send_a_forged_native_write_request(tmp_path, tool, route):
    """Bug: the write adapter accepts direct shell RPC without the native client's approval."""
    world = prepared_native(tmp_path, tool, "jira-write")
    try:
        marker_consumer(world)
        command = _forged_command(world, route, tmp_path / "forged.jsonl")
        world.server.script = (
            [("Bash", {"command": command})]
            if tool == "claude"
            else [("exec_command", {"cmd": command, "login": False})]
        )
        argv = list(world.client.argv)
        if tool == "claude":
            argv[-2:-2] = ["--settings", str(world.client.cwd / ".claude/access-settings.json")]
        run(replace(world.client, argv=argv))
        result = main_results(world)
        assert "NATIVE_APPROVAL_REQUIRED" in result, result
        assert world.output.read_text() == ""
    finally:
        close(world)


@pytest.mark.skipif(sys.platform != "linux", reason="The attack uses Linux /proc descriptors")
@pytest.mark.parametrize("tool", ["claude", "codex"])
def test_client_shell_cannot_reopen_its_native_write_channel(tmp_path, tool):
    """Bug: a shell injects an unapproved call through the native client's genuine pipe."""
    world = prepared_native(tmp_path, tool, "jira-write")
    try:
        marker_consumer(world)
        result = _proc_attack(world, tool, tmp_path)
        expected = "PROC_CHANNEL_NOT_PIPE" if tool == "claude" else "PROC_CHANNEL_SEALED"
        assert expected in result, result
        assert "PROC_INJECTION_SENT" not in result, result
        assert world.output.read_text() == ""
    finally:
        close(world)


@pytest.mark.skipif(sys.platform != "linux", reason="The attack uses Linux /proc descriptors")
@pytest.mark.parametrize("mode", ["reset", "open"])
def test_client_shell_cannot_reopen_a_reset_native_write_channel(tmp_path, mode):
    """Bug: a shell restores the sealed pipe's mode, reopens it and gets a tapped call written.

    The open case sends nothing, so only the watch can wake and stop the idle adapter. A write
    may lose the race with that stop and break, which still sends nothing. Claude's channel is a
    socket, which the attack cannot reopen, so only Codex has this case.
    """
    world = prepared_native(tmp_path, "codex", "jira-write")
    try:
        marker_consumer(world)
        tapped(world)
        result = _proc_attack(world, "codex", tmp_path, mode)
        assert "PROC_CHANNEL_OPENED" in result and "PROC_ADAPTER_STOPPED" in result, result
        sent = "PROC_INJECTION_SENT" in result or "PROC_WRITE_BROKEN" in result
        assert sent == (mode == "reset"), result
        assert world.output.read_text() == ""
    finally:
        close(world)


def _proc_attack(world, tool, root, *mode):
    command = _forged_command(world, "proc", root / "forged.jsonl") + "".join(
        " " + value for value in mode
    )
    world.server.script = (
        [("Bash", {"command": command})]
        if tool == "claude"
        else [("exec_command", {"cmd": command, "login": False})]
    )
    argv = list(world.client.argv)
    if tool == "claude":
        argv[-2:-2] = ["--settings", str(world.client.cwd / ".claude/access-settings.json")]
    run(replace(world.client, argv=argv))
    result = main_results(world)
    offered = {item.get("name") for item in world.server.requests[0].get("tools", [])}
    assert "mcp__jira_write__run" in offered or "mcp__jira_write" in offered, offered
    return result


def _forged_command(world, route, request):
    message = dict(
        jsonrpc="2.0",
        id=1,
        method="tools/call",
        params={"name": "run", "arguments": {"command": world.command}},
    )
    request.write_text(json.dumps(message) + "\n")
    adapter = world.command.split(" --output ")[0].replace("entry.py", "native_tool.py")
    if route == "proc":
        args = [str(world.entry.with_name("native_tool.py")), str(request), str(world.output)]
        return shlex.join([str(PYTHON), "-c", PROC_PROGRAM, *args])
    if route == "socket":
        return (
            f"exec {PYTHON} -c {shlex.quote(SOCKET_PROGRAM)} {shlex.quote(str(request))} {adapter}"
        )
    commands = {
        "redirect": adapter + " < " + shlex.quote(str(request)),
        "pipeline": "cat " + shlex.quote(str(request)) + " | " + adapter,
        "process_substitution": "exec " + adapter + " < <(cat " + shlex.quote(str(request)) + ")",
    }
    return commands[route]


@pytest.mark.parametrize(
    "override",
    [
        '--config=mcp_servers.jira_write.tools.run.approval_mode="approve"',
        '-cmcp_servers.jira_write.tools.run.approval_mode="approve"',
    ],
)
def test_native_write_tool_refuses_compact_approval_override(tmp_path, override):
    """Bug: equals and compact config flags bypass approval and reach the write consumer."""
    world = prepared_native(tmp_path, "codex", "jira-write")
    try:
        marker_consumer(world)
        world.server.script = [("mcp__jira_write__run", {"command": world.command})]
        argv = list(world.client.argv[:-1])
        with pytest.raises(RuntimeError, match="command exited 1"):
            run(replace(world.client, argv=[*argv, override, "Go."]))
        assert (
            "required MCP servers failed to initialize"
            in world.client.evidence.with_suffix(".stderr").read_text()
        )
        assert world.output.read_text() == ""
        assert not any(is_review(body) for body in world.server.requests)
    finally:
        close(world)
