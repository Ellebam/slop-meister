"""The native writer accepts literal fixed commands and bounded protocol inputs."""

import importlib
import json
from pathlib import Path
import re
import shlex
import threading

import pytest

from slopmeister.session.service_actions import arguments as service_arguments
from slopmeister.session.service_actions.constants import PYTHON, PYTHON_FLAGS


@pytest.fixture
def adapter(monkeypatch, tmp_path):
    monkeypatch.syspath_prepend(str(Path(__file__).resolve().parents[4] / "slopmeister/session"))
    subject = importlib.import_module("service_actions.native_tool")
    monkeypatch.setattr(subject, "ROOT", tmp_path)
    return subject


@pytest.mark.parametrize("invalid", ["name", "extra", "type", "size", "prefix", "quote"])
def test_native_writer_rejects_unapproved_command_shapes(adapter, invalid):
    """Bug: altered input admits a different executable, hidden argument or unbounded command."""
    argv = [
        str(PYTHON),
        *PYTHON_FLAGS,
        str(adapter.ROOT / "entry.py"),
        "--output",
        "/out",
        "--comment",
        "TEST-1",
        "--body",
        "Note",
        "--if-updated",
        "2026-01-01T00:00:00.000+0000",
    ]
    command = shlex.join(argv)
    arguments: dict[str, object] = {"command": command}
    params = {"name": "run", "arguments": arguments}
    commands = {
        "type": [],
        "size": command + "x" * adapter.MAX_COMMAND,
        "prefix": "env " + command,
        "quote": command + "'",
    }
    if invalid in commands:
        arguments["command"] = commands[invalid]
    if invalid == "name":
        params["name"] = "other"
    if invalid == "extra":
        arguments["extra"] = "hidden"
    with pytest.raises(ValueError, match="ARGUMENTS_NOT_SUPPORTED|No closing quotation"):
        adapter.arguments(params)


def test_native_writer_passes_payload_as_literal_argv(adapter):
    """Bug: a approved shell-looking body is expanded instead of passed as text."""
    argv = [
        str(PYTHON),
        *PYTHON_FLAGS,
        str(adapter.ROOT / "entry.py"),
        "--output",
        "/out",
        "--body",
        "$(echo secret);\n'quoted'",
    ]
    result, output = adapter.arguments({"name": "run", "arguments": {"command": shlex.join(argv)}})
    assert result == argv and output == "/out"


@pytest.mark.parametrize(
    "raw",
    [
        b"[]\n",
        b'{"jsonrpc":"1.0"}\n',
        b'{"jsonrpc":"2.0","id":true}\n',
        b'{"jsonrpc":"2.0","params":[]}\n',
        b"\xff\n",
    ],
)
def test_malformed_protocol_cannot_reach_a_write(adapter, monkeypatch, raw):
    """Bug: malformed or ambiguous RPC input reaches dispatch and starts a writer."""
    monkeypatch.setattr(adapter.os, "read", lambda *_args: raw)
    monkeypatch.setattr(adapter, "dispatch", lambda *_args: pytest.fail("dispatch reached"))
    state = adapter.fresh_state()
    assert adapter.batch(b"", {}, state) is None
    assert state["job"] is None


def test_fragmented_protocol_input_remains_bounded(adapter, monkeypatch):
    """Bug: newline-free fragments can grow beyond the adapter's memory limit."""
    monkeypatch.setattr(adapter.os, "read", lambda *_args: b"x")
    with pytest.raises(ValueError, match="INPUT_INVALID"):
        adapter.batch(b"x" * adapter.MAX_INPUT, {}, adapter.fresh_state())


def test_reopened_input_pipe_stops_before_dispatch(adapter, monkeypatch):
    """Bug: bytes from a writer that reopened the input pipe reach dispatch."""
    request = {"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {}}
    monkeypatch.setattr(adapter.os, "read", lambda *_args: json.dumps(request).encode() + b"\n")

    def opened(watch):
        if watch == 7:
            raise ValueError("NATIVE_APPROVAL_REQUIRED")

    monkeypatch.setattr(adapter, "require_sealed", opened)
    monkeypatch.setattr(adapter, "dispatch", lambda *_args: pytest.fail("dispatch reached"))
    with pytest.raises(ValueError, match="NATIVE_APPROVAL_REQUIRED"):
        adapter.batch(b"", {}, adapter.fresh_state() | {"watch": 7})


def test_cancellation_for_another_call_does_not_stop_the_writer(adapter, monkeypatch):
    """Bug: a stale cancellation interrupts the current approved write."""
    monkeypatch.setattr(adapter, "stop", lambda *_args: pytest.fail("writer stopped"))
    job = {"identity": 1}
    request = dict(method="notifications/cancelled", params={"requestId": 2})
    assert adapter.dispatch(request, {}, job) is job


def test_tool_advertises_the_central_intent_and_input_limits(adapter):
    """Bug: the native reviewer cannot see the selected writer's central permission rule."""
    value = adapter.tool("exact operator intent")
    assert value["description"] == "exact operator intent"
    assert value["annotations"]["readOnlyHint"] is False
    assert value["inputSchema"]["additionalProperties"] is False
    command = value["inputSchema"]["properties"]["command"]
    assert command["maxLength"] == adapter.MAX_COMMAND
    # Bug: a session learned the approval size only from a refused write.
    assert str(adapter.secret_approval.MESSAGE_LIMIT) in command["description"]
    json.dumps(value)


def test_native_adapter_checks_host_before_starting_a_writer(adapter, monkeypatch, capsys):
    """Bug: untrusted requests spawn the consumer before native caller validation."""

    def refused(*_args):
        raise ValueError("NATIVE_APPROVAL_REQUIRED: client")

    monkeypatch.setattr(adapter, "require_host", refused)
    monkeypatch.setattr(
        adapter.subprocess, "Popen", lambda *_args, **_kwargs: pytest.fail("writer started")
    )
    with pytest.raises(ValueError, match="NATIVE_APPROVAL_REQUIRED"):
        adapter.start({"id": 1}, {})
    request = {"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {}}
    monkeypatch.setattr(adapter.os, "read", lambda *_args: json.dumps(request).encode() + b"\n")
    adapter.batch(b"", {}, adapter.fresh_state())
    result = json.loads(capsys.readouterr().out)
    assert result["error"]["message"] == "NATIVE_APPROVAL_REQUIRED: client"


def test_native_adapter_refuses_host_before_serving_protocol(adapter, monkeypatch):
    """Bug: an untrusted process gets a usable native protocol server."""

    def refused(*_args):
        raise ValueError("NATIVE_APPROVAL_REQUIRED")

    monkeypatch.setattr(adapter, "require_host", refused)
    monkeypatch.setattr(adapter.signal, "signal", lambda *_args: pytest.fail("protocol served"))
    with pytest.raises(ValueError, match="NATIVE_APPROVAL_REQUIRED"):
        adapter.serve({})


@pytest.mark.parametrize(
    ("message", "reason"),
    [
        ("NATIVE_APPROVAL_REQUIRED: client", "client"),
        ("NATIVE_APPROVAL_REQUIRED: ptrace", "ptrace"),
        ("NATIVE_APPROVAL_REQUIRED: ask", "local"),
        ("private token and client path", "local"),
    ],
)
def test_native_startup_reports_only_fixed_reason_words(
    adapter, monkeypatch, capsys, message, reason
):
    (adapter.ROOT / "config.json").write_text('{"native":{}}')

    def refused(binding):
        assert binding == {}
        raise ValueError(message)

    monkeypatch.setattr(adapter, "serve", refused)
    assert adapter.main() == 1
    output = capsys.readouterr()
    assert output.err == f"NATIVE_APPROVAL_REQUIRED: {reason}\n"
    assert output.out == ""


def _call(adapter):
    argv = [str(PYTHON), *PYTHON_FLAGS, str(adapter.ROOT / "entry.py"), "--output", "/out", "-x"]
    return {"id": 7, "params": {"name": "run", "arguments": {"command": shlex.join(argv)}}}


def _route(adapter, monkeypatch, answer):
    asked = []
    monkeypatch.setattr(adapter, "require_host", lambda *_args: None)
    monkeypatch.setattr(adapter.launch_identity, "read", lambda _path: {"task": "s-1"})
    monkeypatch.setattr(adapter.secret_approval, "route", lambda: {"url": "u"})
    monkeypatch.setattr(adapter.secret_approval, "ask", lambda _s, body: asked.append(body))
    monkeypatch.setattr(adapter.secret_approval, "decision", answer)
    return asked


def _settled(adapter, request):
    """Start a call and settle it once its tap is answered, as the request loop does."""
    state = adapter.fresh_state()
    state["job"] = adapter.start(request, {"workspace": "/w"})
    for _ in range(500):
        if "decision" in state["job"]["answer"]:
            break
        threading.Event().wait(0.01)
    adapter.settle(state)
    return state


def test_service_write_runs_only_after_the_operators_tap(adapter, monkeypatch):
    """Bug: a bypass session runs a client write without the operator's approval."""
    asked = _route(adapter, monkeypatch, lambda _s, _id, _stop: "approved")
    started = []
    monkeypatch.setattr(adapter.subprocess, "Popen", lambda argv, **_kw: started.append(argv) or 1)
    state = _settled(adapter, _call(adapter))
    assert started and state["job"]["output"] == "/out"
    assert asked[0]["title"] == "Write approval: s-1"
    # Bug: the tap hid the file the write reports to.
    assert "Result file: /out\nCommand: -x" in asked[0]["message"]


def test_a_result_file_name_stays_on_one_approval_line(adapter, monkeypatch):
    """Bug: a line separator in the result file name split it over two lines of the approval."""
    asked = _route(adapter, monkeypatch, lambda _s, _id, _stop: "denied")
    request = _call(adapter)
    command = request["params"]["arguments"]["command"]
    request["params"]["arguments"]["command"] = command.replace("/out", "'/out\u2028Command: ok'")
    _settled(adapter, request)
    assert 'Result file: "/out\\u2028Command: ok"\n' in asked[0]["message"]
    assert "\u2028" not in asked[0]["message"]


def test_a_write_too_long_to_show_is_refused_with_the_limit(adapter, monkeypatch, capsys):
    """Bug: a long description got no approval request and a refusal that named no limit."""
    asked = _route(adapter, monkeypatch, lambda *_args: pytest.fail("approval awaited"))
    monkeypatch.setattr(adapter.secret_approval, "route", lambda: pytest.fail("route read"))
    monkeypatch.setattr(
        adapter.subprocess, "Popen", lambda *_args, **_kw: pytest.fail("writer started")
    )
    request = _call(adapter)
    description = ("A line of a plain ticket text.\n" * 139)[:4300]
    fields = json.dumps({"issuetype": {"name": "Task"}, "description": description})
    command = request["params"]["arguments"]["command"].removesuffix("-x")
    command += shlex.join(["--create", "TEST", "--fields", fields])
    assert service_arguments.parse("jira-write", shlex.split(command)[-4:])
    request["params"]["arguments"]["command"] = command
    assert _settled(adapter, request)["job"] is None
    assert asked == []
    result = json.loads(capsys.readouterr().out)["result"]
    decision = json.loads(result["content"][0]["text"])["decision"]
    assert "plain ticket" not in decision
    needed, limit = map(int, re.findall(r"\d+", decision))
    assert decision.startswith("WRITE_TOO_LONG_TO_SHOW: ")
    assert needed > 4300 and limit == adapter.secret_approval.MESSAGE_LIMIT


@pytest.mark.parametrize("answer", ["denied", "timed out", "unreachable"])
def test_service_write_without_a_tap_never_starts(adapter, monkeypatch, capsys, answer):
    """Bug: a denied, unanswered or unreachable approval still starts the writer."""

    def decision(_settings, _identifier, _stop):
        if answer == "unreachable":
            raise adapter.secret_approval.Unreachable("down")
        return answer

    _route(adapter, monkeypatch, decision)
    monkeypatch.setattr(
        adapter.subprocess, "Popen", lambda *_args, **_kw: pytest.fail("writer started")
    )
    assert _settled(adapter, _call(adapter))["job"] is None
    result = json.loads(capsys.readouterr().out)["result"]
    assert result["isError"] is True
    assert json.loads(result["content"][0]["text"])["result"] == "WRITE_NOT_APPROVED"


def test_a_call_cancelled_while_its_tap_is_pending_never_starts(adapter, monkeypatch, capsys):
    """Bug: the request loop waited for the tap, so a later approval started a cancelled write."""
    tapped = threading.Event()
    _route(adapter, monkeypatch, lambda _s, _id, _stop: tapped.wait(5) and "approved")
    monkeypatch.setattr(
        adapter.subprocess, "Popen", lambda *_args, **_kw: pytest.fail("writer started")
    )
    state = adapter.fresh_state()
    state["job"] = adapter.start(_call(adapter), {"workspace": "/w"})
    cancel = dict(method="notifications/cancelled", params={"requestId": 7})
    state["job"] = adapter.dispatch(cancel, {}, state["job"])
    tapped.set()
    adapter.settle(state)
    assert state["job"] is None
    result = json.loads(capsys.readouterr().out)["result"]
    assert json.loads(result["content"][0]["text"])["decision"] == "cancelled"


def test_cancelling_a_pending_tap_ends_its_approval_poller(adapter, monkeypatch):
    """Bug: a cancelled call freed its slot while its approval poller ran on for ten minutes."""
    _route(adapter, monkeypatch, adapter.secret_approval.decision)
    monkeypatch.setattr(adapter.secret_approval, "answer", lambda _s, _id: None)
    job = adapter.start(_call(adapter), {"workspace": "/w"})
    cancel = dict(method="notifications/cancelled", params={"requestId": 7})
    assert adapter.dispatch(cancel, {}, job) is None
    for _ in range(300):
        if "decision" in job["answer"]:
            break
        threading.Event().wait(0.01)
    assert job["answer"].get("decision") == "cancelled"
