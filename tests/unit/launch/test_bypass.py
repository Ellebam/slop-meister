"""A plot that opts into unattended sessions starts every launch and redispatch in bypass mode,
with no saved rule showing a menu. Every other plot asks first."""

import pytest

from slopmeister.launch import command, native_check
from tests.unit.launch.test_command import _launch


def _unattended(tmp_path, monkeypatch, unattended=True):
    launch = _launch(tmp_path, "claude", monkeypatch)
    launch.wt, launch.unattended = tmp_path / "workspace", unattended
    return launch


@pytest.mark.parametrize("selected", [False, True])
def test_claude_service_action_skips_permission_menus(tmp_path, monkeypatch, selected):
    """Bug: a service-action session starts in another mode and the native gate refuses it."""
    launch = _unattended(tmp_path, monkeypatch)
    if selected:
        config = launch.wt / ".claude/service-actions/mcp.json"
        config.parent.mkdir(parents=True)
        config.write_text('{"mcpServers":{}}')
    line = command.line(launch)
    assert "--dangerously-skip-permissions" in line and "--permission-mode" not in line
    assert ("--mcp-config" in line) == selected


def test_plot_without_the_opt_in_asks_first(tmp_path, monkeypatch):
    launch = _unattended(tmp_path, monkeypatch, unattended=False)
    line = command.line(launch)
    assert command.CLAUDE_ASK in line and command.SKIP not in line
    assert command.CLAUDE_ASK.split()[-1] in native_check._argv(launch)


@pytest.mark.parametrize("gate", ["accepts --permission-mode auto only", "accepts the skip flag"])
def test_redispatch_with_a_saved_legacy_write_gate_starts_in_bypass(tmp_path, monkeypatch, gate):
    """Bug: a session prepared before bypass mode keeps a write gate that accepts only auto mode,
    and its redispatch starts in auto mode, which shows permission menus."""
    launch = _unattended(tmp_path, monkeypatch)
    launch.redispatch = True
    folder = launch.wt / ".claude/service-actions/jira-write/service_actions"
    folder.mkdir(parents=True)
    (folder / "native_gate.py").write_text(gate)
    line = command.line(launch)
    assert command.SKIP in line and "--permission-mode" not in line


def test_redispatch_preflight_and_worker_read_the_same_settings(tmp_path, monkeypatch):
    """Bug: the preflight read one settings file and the worker another, so the write gate
    refused the worker it had admitted in the preflight."""
    launch = _unattended(tmp_path, monkeypatch)
    launch.redispatch = True
    settings = str(launch.wt / ".claude/access-settings.json")
    assert f"--settings {command.shq(settings)}" in command.line(launch)
    argv = native_check._argv(launch)
    assert argv[argv.index("--settings") + 1] == settings and command.SKIP in argv
