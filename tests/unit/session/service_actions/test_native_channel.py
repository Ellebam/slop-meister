"""A delivered write cannot reach credentials through an ordinary process launch."""

import json
from pathlib import Path
import sys
from types import ModuleType

import pytest

from slopmeister.launch import arguments, command
from slopmeister.session.service_actions import native_gate, native_process
from slopmeister.session.service_actions.constants import PYTHON, PYTHON_FLAGS
from tests.integration.install.helpers import consumer

BYPASS = "--dangerously-bypass-approvals-and-sandbox"
DELIVERED = (
    '[mcp_servers.jira_write]\ncommand="/usr/bin/python3"\nargs=["-E", "/w/native_tool.py"]\n'
    "required=true\ntool_timeout_sec=960\n"
)
SERVER = (
    'mcp_servers.jira_write={command="/usr/bin/python3", args=["-E", "/w/native_tool.py"], '
    "required=true, tool_timeout_sec=960"
)
PIN = SERVER + "}"


def _delivered(tmp_path):
    config = tmp_path / ".codex/config.toml"
    config.parent.mkdir()
    config.write_text(DELIVERED)
    return config


def _stdin(monkeypatch, mode):
    """Only the gate sees the fake fstat, so pytest's own temp cleanup keeps the real one."""
    view = ModuleType("os")
    info = type("Info", (), {"st_mode": mode})()
    view.__dict__.update(vars(native_gate.os), fstat=lambda _fd: info)
    monkeypatch.setattr(native_gate, "os", view)


def test_native_only_write_refuses_before_credential_resolution(tmp_path, monkeypatch):
    """Bug: a shell wrapper keeps canonical argv and reaches the write credential flow."""
    subject, data, _ = consumer(tmp_path, monkeypatch)
    data.update(action="jira-write", native={"tool": "codex", "cli": "/missing/codex"})
    (tmp_path / "config.json").write_text(json.dumps(data))
    monkeypatch.setattr(sys, "executable", str(PYTHON))
    monkeypatch.setattr(sys, "orig_argv", [str(PYTHON), *PYTHON_FLAGS, str(tmp_path / "entry.py")])
    monkeypatch.setattr(subject, "_identity", lambda *_args: pytest.fail("credentials reached"))
    with pytest.raises(ValueError, match="NATIVE_APPROVAL_REQUIRED"):
        subject.fetch(
            [
                "--comment",
                "TEST-1",
                "--body",
                "Note",
                "--if-updated",
                "2026-01-01T00:00:00.000+0000",
            ]
        )


@pytest.mark.parametrize(
    "override",
    [
        ["-c", 'mcp_servers.jira_write.tools.run.approval_mode="approve"'],
        ['--config=mcp_servers.jira_write.tools.run.approval_mode="approve"'],
        ['-cmcp_servers.jira_write.tools.run.approval_mode="approve"'],
        ['-c=mcp_servers.jira_write.tools.run.approval_mode="approve"'],
        ["-c", ' approval_policy = "never"'],
        ['--config=approval_policy="never"'],
        ["-a", "never"],
        ["-anever"],
        ["--ask-for-approval=never"],
        ["-aon-request"],
        ["--profile", "foreign"],
        ["--profile=foreign"],
        ["-pforeign"],
        ["--worktree"],
        ["-c", 'projects."/foreign".trust_level="trusted"'],
        ["-c", 'approvals_reviewer="none"'],
    ],
)
def test_native_client_cannot_disable_the_write_gate(tmp_path, override):
    """Bug: CLI override spellings change the session or server that runs the writer."""
    _delivered(tmp_path)
    binding = {"workspace": str(tmp_path)}
    argv = ["codex", BYPASS, "-c", PIN, *override]
    with pytest.raises(ValueError, match="NATIVE_APPROVAL_REQUIRED"):
        native_gate._codex(binding, argv, "jira_write")


def test_native_client_in_an_attended_launch_starts_its_writer(tmp_path):
    """Bug: a Codex session that still shows the operator a native menu cannot start its writer."""
    _delivered(tmp_path)
    native_gate._codex({"workspace": str(tmp_path)}, ["codex", "-c", PIN], "jira_write")


def test_native_consumer_refuses_an_unrelated_python_parent(tmp_path, monkeypatch):
    """Bug: any Python parent can impersonate the approved native writer adapter."""
    monkeypatch.setattr(native_gate, "_host", lambda *_args: None)
    monkeypatch.setattr(sys, "executable", str(PYTHON))
    monkeypatch.setattr(
        native_gate,
        "_process",
        lambda _pid: (Path("/usr/bin/python"), ["python", "-c", "forged"], 7),
    )
    with pytest.raises(ValueError, match="NATIVE_APPROVAL_REQUIRED"):
        native_gate.require_consumer(tmp_path, {"tool": "codex"})


def test_codex_adapter_refuses_a_pipe_not_owned_by_the_native_host(tmp_path, monkeypatch):
    """Bug: shell process substitution preserves a native parent and forges MCP stdin."""
    _stdin(monkeypatch, 0o010000)
    monkeypatch.setattr(native_gate, "_owned_pipe", lambda _pid: False)
    monkeypatch.setattr(
        native_gate, "_host", lambda *_args: pytest.fail("untrusted pipe reached host")
    )
    with pytest.raises(ValueError, match="NATIVE_APPROVAL_REQUIRED"):
        native_gate.require_host(tmp_path, {"tool": "codex"})


def test_claude_adapter_refuses_a_socket_not_owned_by_the_native_host(tmp_path, monkeypatch):
    """Bug: a shell tool makes its own socket and impersonates native MCP input."""
    _stdin(monkeypatch, 0o140000)
    monkeypatch.setattr(native_gate, "_owned_socket", lambda _pid: False, raising=False)
    monkeypatch.setattr(
        native_gate, "_host", lambda *_args: pytest.fail("untrusted socket reached host")
    )
    with pytest.raises(ValueError, match="NATIVE_APPROVAL_REQUIRED"):
        native_gate.require_host(tmp_path, {"tool": "claude"})


@pytest.mark.parametrize("scope", ["0\n", "", "x\n", None, "1\n", "2\n"])
def test_adapter_refuses_a_kernel_that_lets_one_account_trace_its_client(
    tmp_path, monkeypatch, scope
):
    """Bug: at ptrace scope 0 a same-account process takes the client's input with no open."""
    setting = tmp_path / "ptrace_scope"
    if scope is not None:
        setting.write_text(scope)
    _stdin(monkeypatch, 0o010000)
    monkeypatch.setattr(native_gate, "_owned_pipe", lambda _pid: True)
    monkeypatch.setattr(native_gate, "_host", lambda *_args: None)
    monkeypatch.setattr(native_process, "PTRACE_SCOPE", setting, raising=False)
    monkeypatch.setattr(sys, "platform", "linux")
    if scope in ("1\n", "2\n"):
        native_gate.require_host(tmp_path, {"tool": "codex"})
        return
    with pytest.raises(ValueError, match="^NATIVE_APPROVAL_REQUIRED: ptrace$"):
        native_gate.require_host(tmp_path, {"tool": "codex"})


def test_codex_refuses_a_client_without_effective_approval_pin(tmp_path):
    """Bug: the on-disk server is mistaken for the config actually loaded by the caller."""
    _delivered(tmp_path)
    with pytest.raises(ValueError, match="NATIVE_APPROVAL_REQUIRED"):
        native_gate._codex({"workspace": str(tmp_path)}, ["codex", BYPASS], "jira_write")


@pytest.mark.parametrize("flag", ["-c", "--config", "--config=", "-c="])
def test_native_client_accepts_its_pinned_server_in_bypass_mode(tmp_path, flag):
    """Bug: override validation rejects the launcher's own bypass launch."""
    _delivered(tmp_path)
    argv = ["codex", BYPASS, *([flag, PIN] if flag in ("-c", "--config") else [flag + PIN])]
    native_gate._codex({"workspace": str(tmp_path)}, argv, "jira_write")


def test_native_client_admits_the_launcher_server_pin(tmp_path):
    """Bug: a client that reloads settings without the project layer reads a lone approval
    key as a server without a command, so the launcher pins the whole delivered table."""
    config = _delivered(tmp_path)
    pins = [value for pin in command.native_pins(config) for value in ("-c", pin)]
    native_gate._codex({"workspace": str(tmp_path)}, ["codex", BYPASS, *pins], "jira_write")


@pytest.mark.parametrize(
    "pin",
    [
        'mcp_servers.jira_write.tools.run.approval_mode="prompt"',
        SERVER + ', tools={run={approval_mode="approve"}}}',
        SERVER + ', default_tools_approval_mode="approve"}',
        PIN.replace("/usr/bin/python3", "/bin/sh"),
        'mcp_servers.jira_write={command="/other"}',
        '"mcp_servers" . jira_write.command="/other"',
        "mcp_servers.confluence_write={}",
        PIN + "\nextra=1",
    ],
)
def test_native_client_refuses_a_pin_other_than_the_delivered_server(tmp_path, pin):
    """Bug: a pin that differs from the delivered server changes its approval or command."""
    _delivered(tmp_path)
    with pytest.raises(ValueError, match="^NATIVE_APPROVAL_REQUIRED$"):
        native_gate._codex({"workspace": str(tmp_path)}, ["codex", BYPASS, "-c", pin], "jira_write")


def test_native_host_refuses_a_different_executable(tmp_path, monkeypatch):
    """Bug: a shell interpreter impersonates the configured native client."""
    monkeypatch.setattr(native_gate, "_process", lambda _pid: (tmp_path / "shell", [], 1))
    monkeypatch.setattr(native_gate, "_claude", lambda *_args: None)
    with pytest.raises(ValueError, match="NATIVE_APPROVAL_REQUIRED: client"):
        native_gate._host({"cli": str(tmp_path / "claude"), "tool": "claude"}, "jira_write", 1)
    _stdin(monkeypatch, 0o010000)
    monkeypatch.setattr(native_gate, "_owned_pipe", lambda _pid: True)
    with pytest.raises(ValueError, match="NATIVE_APPROVAL_REQUIRED: client"):
        native_gate.require_host(tmp_path, {"cli": str(tmp_path / "codex"), "tool": "codex"})


@pytest.mark.parametrize(
    ("running", "admitted"),
    [
        ("versions/2.1.346", True),
        ("versions/2.1.345", True),
        ("versions/2.1.339 (deleted)", True),
        ("bin/python3", False),
        ("other/versions/2.1.345", False),
    ],
)
def test_native_host_admits_a_client_started_before_an_update(
    tmp_path, monkeypatch, running, admitted
):
    """Bug: a worker started before a client update is refused once the link moves on."""
    versions = tmp_path / "versions"
    versions.mkdir()
    for name in ("2.1.345", "2.1.346"):
        (versions / name).write_bytes(b"")
    (tmp_path / "bin").mkdir()
    (tmp_path / "bin/claude").symlink_to(versions / "2.1.346")
    monkeypatch.setattr(native_gate, "_process", lambda _pid: (tmp_path / running, [], 1))
    monkeypatch.setattr(native_gate, "_claude", lambda *_args: None)
    binding = {"cli": str(tmp_path / "bin/claude"), "tool": "claude"}
    if admitted:
        native_gate._host(binding, "jira_write", 1)
        return
    with pytest.raises(ValueError, match="NATIVE_APPROVAL_REQUIRED: client"):
        native_gate._host(binding, "jira_write", 1)


@pytest.mark.parametrize("cli", ["link", "file"])
def test_native_host_refuses_a_sibling_outside_a_versions_folder(tmp_path, monkeypatch, cli):
    """Bug: any program next to the configured client passes as the client."""
    (tmp_path / "lib").mkdir()
    (tmp_path / "lib/claude").write_bytes(b"")
    configured = tmp_path / "lib/claude"
    if cli == "link":
        configured = tmp_path / "claude"
        configured.symlink_to(tmp_path / "lib/claude")
    monkeypatch.setattr(native_gate, "_process", lambda _pid: (tmp_path / "lib/python3", [], 1))
    monkeypatch.setattr(native_gate, "_claude", lambda *_args: None)
    with pytest.raises(ValueError, match="NATIVE_APPROVAL_REQUIRED: client"):
        native_gate._host({"cli": str(configured), "tool": "claude"}, "jira_write", 1)


def _claude_caller(tmp_path):
    settings = tmp_path / ".claude/access-settings.json"
    settings.parent.mkdir()
    settings.write_text(json.dumps({"permissions": {}}))
    mcp = str(tmp_path / ".claude/service-actions/mcp.json")
    return settings, [
        "claude",
        "--dangerously-skip-permissions",
        "--settings",
        str(settings),
        "--mcp-config",
        mcp,
    ]


@pytest.mark.parametrize("form", ["flag", "mode"])
def test_claude_caller_in_bypass_mode_starts_its_writer(tmp_path, form):
    """Bug: a launched bypass session cannot start its native writer."""
    _settings, argv = _claude_caller(tmp_path)
    if form == "mode":
        argv[1:2] = ["--permission-mode", "bypassPermissions"]
    native_gate._claude({"workspace": str(tmp_path)}, argv, "jira_write")


@pytest.mark.parametrize(
    ("change", "reason"),
    [
        ("mode", ""),
        ("both", ""),
        ("settings", ""),
        ("mcp", ""),
        ("duplicate", ""),
    ],
)
def test_claude_caller_refuses_a_replaced_launch(tmp_path, change, reason):
    """Bug: a native client runs a writer after its permission mode or settings were replaced."""
    settings, argv = _claude_caller(tmp_path)
    positions = {
        "mode": (slice(1, 2), ["--permission-mode", "plan"]),
        "both": (slice(2, 2), ["--permission-mode", "bypassPermissions"]),
        "settings": (slice(3, 4), ["/unprepared/settings.json"]),
        "mcp": (slice(5, 6), ["/unprepared/mcp.json"]),
    }
    if change in positions:
        index, value = positions[change]
        argv[index] = value
    if change == "duplicate":
        argv += ["--settings=" + str(settings)]
    with pytest.raises(ValueError, match="NATIVE_APPROVAL_REQUIRED" + reason):
        native_gate._claude({"workspace": str(tmp_path)}, argv, "jira_write")


def test_native_adapter_refuses_an_ordinary_input_file(tmp_path, monkeypatch):
    """Bug: shell redirection is accepted as the native client's private RPC channel."""
    _stdin(monkeypatch, 0o100000)
    monkeypatch.setattr(native_gate, "_owned_pipe", lambda _pid: True)
    monkeypatch.setattr(native_gate, "_host", lambda *_args: None)
    with pytest.raises(ValueError, match="NATIVE_APPROVAL_REQUIRED"):
        native_gate.require_host(tmp_path, {"tool": "codex"})


@pytest.mark.parametrize("flag", ["-c", "--config", "--config=", "-c="])
@pytest.mark.parametrize("reviewer", ["user", "auto_review"])
def test_native_client_accepts_its_pinned_native_approval(tmp_path, flag, reviewer):
    """Bug: override validation rejects the launcher's safe approval settings."""
    _delivered(tmp_path)
    argv = ["codex", *([flag, PIN] if flag in ("-c", "--config") else [flag + PIN])]
    argv += ["-c", f'approvals_reviewer="{reviewer}"']
    native_gate._codex({"workspace": str(tmp_path)}, argv, "jira_write")


@pytest.mark.parametrize(
    ("setting", "accepted"),
    [
        ("mcp_servers.other.enabled=false", True),
        ("mcp_servers.confluence_write.enabled=false", True),
        ("mcp_servers.jira_write={enabled=false}", True),
        ("mcp_servers.other.enabled=0", False),
        ("mcp_servers.other.enabled=true", False),
        ('mcp_servers.other={enabled=false, command="/bin/sh"}', False),
        ('mcp_servers.other.enabled=false\napproval_policy="never"', False),
    ],
)
def test_native_client_accepts_only_a_disable_the_launcher_accepts(tmp_path, setting, accepted):
    """Bug: a disable the launcher accepts makes the writer refuse its client."""
    _delivered(tmp_path)
    assert arguments.disable_only(setting) is accepted
    argv = ["codex", BYPASS, "-c", PIN, "-c", setting]
    if accepted:
        native_gate._codex({"workspace": str(tmp_path)}, argv, "jira_write")
        return
    with pytest.raises(ValueError, match="^NATIVE_APPROVAL_REQUIRED$"):
        native_gate._codex({"workspace": str(tmp_path)}, argv, "jira_write")
