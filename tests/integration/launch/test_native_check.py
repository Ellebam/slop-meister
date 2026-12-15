"""The launch preflight starts the delivered write tools the way the worker's client will."""

import errno
import json
import os
from pathlib import Path
import shlex
import signal
import subprocess
import sys
import time

import pytest

from slopmeister.launch import command, native_check
from slopmeister.launch.model import Launch, Stop
from slopmeister.session.service_actions import native_gate

STANDIN = """#!{python}
import json, os, sys, time
if sys.argv[1:] == ["--version"]:
    print("standin 9.9")
    raise SystemExit
server = sys.argv[sys.argv.index("app-server"):] if "app-server" in sys.argv else []
if "--dangerously-bypass-approvals-and-sandbox" in server:
    raise SystemExit("error: unexpected argument")  # The real app server exits the same way.
seen = {{"argv": sys.argv[1:], "orca": [k for k in os.environ if k.startswith("ORCA_")]}}
open(os.environ["STANDIN_SEEN"], "w").write(json.dumps(seen))
fail = os.environ.get("STANDIN_FAIL", "")
if fail == "malformed":
    print("PRIVATE_REPLY_NOT_JSON", flush=True)
if fail == "shape":
    print("[]", flush=True)
if fail == "oversize":
    sys.stdout.write("x" * 2048); sys.stdout.flush(); time.sleep(60)
for line in sys.stdin:
    asked = json.loads(line)
    open(os.environ["STANDIN_SEEN"] + ".asked", "a").write(line)
    if asked.get("type") == "control_request":
        status = [{{"name": "jira_write", "status": fail or "connected"}}]
        answer = {{"mcpServers": status}} if asked["request"]["subtype"] == "mcp_status" else {{}}
        reply = {{"subtype": "success", "request_id": asked["request_id"], "response": answer}}
        reply = {{"type": "control_response", "response": reply}}
        print(json.dumps({{"type": "system"}}) + "\\n" + json.dumps(reply), flush=True)
    elif "id" in asked and asked["method"] == fail:
        error = {{"code": -32603, "message": "failed to load workspace requirements"}}
        print(json.dumps({{"id": asked["id"], "error": error}}), flush=True)
    elif "id" in asked:
        reply = {{"id": asked["id"], "result": {{}}}}
        print(json.dumps({{"method": "account/updated"}}) + "\\n" + json.dumps(reply), flush=True)
"""

SERVER = '[mcp_servers.jira_write]\ncommand="/p"\nrequired=true\n'
PLOT_SERVER = '[mcp_servers.ios-simulator]\ncommand="npx"\nargs=["-y"]\n'


def _launch(tmp_path: Path, monkeypatch, tool: str) -> Launch:
    # A notification and a reply arrive in one read, which must not wait out the deadline.
    monkeypatch.setattr(native_check, "WAIT", 5)
    monkeypatch.setenv("HOME", str(tmp_path))
    monkeypatch.setenv("CODEX_HOME", str(tmp_path / "codex-home"))
    monkeypatch.setenv("STANDIN_SEEN", str(tmp_path / "seen.json"))
    monkeypatch.setenv("ORCA_PANE_KEY", "pane")
    client = tmp_path / ".local/bin/codex"
    client.parent.mkdir(parents=True)
    client.write_text(STANDIN.format(python=sys.executable))
    client.chmod(0o755)
    launch = Launch("scratch", "scratch-one", "", tool=tool, claude_bin=str(client))
    launch.wt = tmp_path / "wt"
    if tool == "codex":
        (launch.wt / ".codex").mkdir(parents=True)
        (launch.wt / ".codex/config.toml").write_text(SERVER)
    else:
        (launch.wt / ".claude/service-actions").mkdir(parents=True)
        servers = {"mcpServers": {"jira_write": {"command": "/p", "args": []}}}
        (launch.wt / ".claude/service-actions/mcp.json").write_text(json.dumps(servers))
    return launch


@pytest.mark.parametrize(("tool", "fail"), [("codex", "account/read"), ("claude", "failed")])
def test_preflight_stops_and_names_the_write_tools_and_client(tmp_path, monkeypatch, tool, fail):
    """Bug: a client update breaks the write tools and the launch reports an account error."""
    launch = _launch(tmp_path, monkeypatch, tool)
    monkeypatch.setenv("STANDIN_FAIL", fail)
    with pytest.raises(Stop) as stopped:
        native_check.check(launch)
    # The client's error text stays out of the launch message, it may carry account details.
    reason = "account/read failed" if tool == "codex" else "jira_write failed"
    assert f"native write tools jira_write cannot start on standin 9.9: {reason}" in (
        stopped.value.text
    )
    assert "Nothing opened" in stopped.value.text


@pytest.mark.parametrize("unattended", [False, True])
@pytest.mark.parametrize("tool", ["codex", "claude"])
def test_preflight_starts_the_worker_client_settings(
    tmp_path, monkeypatch, capsys, tool, unattended
):
    """Bug: the preflight starts a client unlike the worker's, with arguments the app server or the
    write tools refuse, reports itself to Orca, or trusts the workspace in the operator's Codex
    store. Only a plot with target.unattended = true starts it in bypass mode."""
    launch = _launch(tmp_path, monkeypatch, tool)
    launch.unattended = unattended
    native_check.check(launch)
    seen = json.loads((tmp_path / "seen.json").read_text())
    if tool == "codex":
        if unattended:
            assert seen["argv"][:2] == ["--dangerously-bypass-approvals-and-sandbox", "app-server"]
        else:
            assert seen["argv"][0] == "app-server"
            assert 'approval_policy="on-request"' in seen["argv"]
        asked = [
            json.loads(line) for line in (tmp_path / "seen.json.asked").read_text().splitlines()
        ]
        start = next(message for message in asked if message.get("method") == "thread/start")
        # A thread started with a cwd marks that folder trusted in the operator's Codex store.
        assert start["params"] == {"ephemeral": True}
        assert command.native_pins(launch.wt / ".codex/config.toml")[0] in seen["argv"]
        # The write tools check the same client arguments before they answer the preflight.
        native_gate._codex({"workspace": str(launch.wt)}, ["codex", *seen["argv"]], "jira_write")
    else:
        assert ("--dangerously-skip-permissions" in seen["argv"]) is unattended
        if not unattended:
            assert seen["argv"][seen["argv"].index("--permission-mode") + 1] == "auto"
        assert str(launch.wt / ".claude/access-settings.json") in seen["argv"]
    assert seen["orca"] == []
    assert "native write tools jira_write started in a preflight" in capsys.readouterr().out


@pytest.mark.parametrize("tool", ["codex", "claude"])
def test_preflight_skips_a_workspace_without_write_tools(tmp_path, monkeypatch, tool):
    """Bug: a plot that declares no write action is blocked by the write-tool preflight."""
    launch = _launch(tmp_path, monkeypatch, tool)
    for delivered in (".codex/config.toml", ".claude/service-actions/mcp.json"):
        (launch.wt / delivered).unlink(missing_ok=True)
    native_check.check(launch)
    assert not (tmp_path / "seen.json").exists()


def test_preflight_leaves_plot_servers_to_the_session(tmp_path, monkeypatch):
    """Bug: an optional plot server is started and reported as a native write tool."""
    launch = _launch(tmp_path, monkeypatch, "codex")
    config = launch.wt / ".codex/config.toml"
    assert native_check.writers(launch) == ["jira_write"]
    config.write_text(config.read_text() + PLOT_SERVER)
    assert native_check.writers(launch) == ["jira_write"]
    config.write_text(PLOT_SERVER)
    assert native_check.writers(launch) == []


@pytest.mark.parametrize(
    ("fault", "reason"),
    [
        ("malformed", "invalid native-client reply"),
        ("shape", "invalid native-client reply"),
        ("oversize", "frame exceeds the size limit"),
    ],
)
def test_untrusted_client_frames_are_refused_without_echoing_them(
    tmp_path, monkeypatch, fault, reason
):
    """Bug: a malformed, non-object or unbounded client frame crashes or floods the launch."""
    launch = _launch(tmp_path, monkeypatch, "codex")
    monkeypatch.setattr(native_check, "EXIT_WAIT", 0.01)
    monkeypatch.setattr(native_check, "MAX_FRAME_BYTES", 1024)
    monkeypatch.setenv("STANDIN_FAIL", fault)
    with pytest.raises(Stop, match=reason) as stopped:
        native_check.check(launch)
    assert "PRIVATE_REPLY" not in stopped.value.text


GROUP = """import subprocess, sys, time
subprocess.Popen([sys.executable, "-c", "import time; time.sleep(60)"])
sys.stdin.read() if "--exit-on-close" in sys.argv else time.sleep(60)
"""


def _gone(group: int) -> bool:
    """The killed tool server stays a group member until its new parent reaps it."""
    deadline = time.monotonic() + 5
    while True:
        try:
            os.killpg(group, 0)
        except ProcessLookupError:
            return True
        except PermissionError as error:
            if error.errno != errno.EPERM or time.monotonic() >= deadline:
                raise
        else:
            if time.monotonic() >= deadline:
                return False
        time.sleep(0.05)


def _group(tmp_path: Path, *argv: str) -> tuple[list[str], Launch]:
    launch = Launch("scratch", "scratch-one", "", tool="claude")
    launch.wt = tmp_path
    return [sys.executable, "-c", GROUP, *argv], launch


def test_failed_selector_setup_stops_the_started_client(tmp_path, monkeypatch):
    """Bug: the client and its tool servers keep running when the selector setup fails."""
    started = []
    popen = subprocess.Popen

    def recorded(*args, **kwargs):
        started.append(popen(*args, **kwargs))
        return started[-1]

    def broken():
        raise OSError("no selector")

    monkeypatch.setattr(native_check.subprocess, "Popen", recorded)
    monkeypatch.setattr(native_check.selectors, "DefaultSelector", broken)
    with pytest.raises(OSError, match="no selector"):
        native_check.Client(*_group(tmp_path))
    assert started[0].returncode == -signal.SIGKILL and _gone(started[0].pid)


def test_cleanup_accepts_eperm_only_after_the_client_exits(tmp_path, monkeypatch):
    """macOS can deny a group signal when only the unreaped client remains."""
    launch = _launch(tmp_path, monkeypatch, "codex")
    client = native_check.Client([str(launch.codex_bin)], launch)

    def denied(pid, sig):
        raise PermissionError(errno.EPERM, "group signal denied")

    monkeypatch.setattr(os, "killpg", denied)
    try:
        with pytest.raises(PermissionError, match="group signal denied"):
            client.stop(0)
    finally:
        client.close()
    assert client.process.returncode == 0


def test_cleanup_stops_the_tool_servers_before_it_reaps_the_client(tmp_path, monkeypatch):
    """Bug: the leader is reaped first, so the group signal can reach a reused process ID."""
    client = native_check.Client(*_group(tmp_path, "--exit-on-close"))
    killpg, leader = os.killpg, []

    def checked(pid, sig):
        leader.append(client.process.returncode)
        killpg(pid, sig)

    monkeypatch.setattr(native_check.os, "killpg", checked)
    client.close()
    assert leader == [None] and client.process.returncode == 0 and _gone(client.process.pid)


@pytest.mark.parametrize("server", ["jira_write", "ios-simulator"])
def test_preflight_and_worker_keep_an_accepted_disable(tmp_path, monkeypatch, capsys, server):
    """Bug: the whole-server pins enable a disabled writer again, the preflight still requires
    it, and a disabled plot server makes the writer refuse its client."""
    launch = _launch(tmp_path, monkeypatch, "codex")
    (launch.wt / ".codex/config.toml").write_text(SERVER + PLOT_SERVER)
    disable = f"mcp_servers.{server}.enabled=false"
    launch.extra = ["-c", disable]
    worker = shlex.split(command.line(launch).split(" && ", 1)[1])
    pin = command.native_pins(launch.wt / ".codex/config.toml")[0]
    assert worker.index(disable, worker.index(pin)) > worker.index(pin)
    native_check.check(launch)
    if server == "jira_write":
        assert not (tmp_path / "seen.json").exists() and capsys.readouterr().out == ""
        return
    seen = json.loads((tmp_path / "seen.json").read_text())["argv"]
    assert seen.index(disable) > seen.index(pin)
    for argv in (seen, worker[worker.index("--no-daemon") :]):
        native_gate._codex({"workspace": str(launch.wt)}, ["codex", *argv], "jira_write")
