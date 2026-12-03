"""Installation snapshots selected action payloads in both workspace shapes."""

import json
import os
from pathlib import Path
from unittest.mock import patch

import pytest

from slopmeister.install import snapshot
from slopmeister.install.check import state_directory
from slopmeister.install.models import InstallRequest
from slopmeister.install.prepare import prepare
from slopmeister.install.service_actions import SHEBANG
from slopmeister.session.verify import snapshot as files
from tests.integration.install.helpers import ROOT, profile, unlock_deliveries
from tests.support.installed_actions import _command, _fixture
from tests.support.repos import git


def _assert_payload(workspace):
    assert "approvals_reviewer" not in (workspace / ".codex/config.toml").read_text()
    instructions = (workspace / "AGENTS.md").read_text()
    assert "taps approve. In an unattended launch no client menu appears." in instructions
    assert "In an ask-first launch the client's own approval comes first" in instructions
    assert "operator as reviewer" not in instructions
    settings = json.loads((workspace / ".claude/access-settings.json").read_text())
    reader = "service-actions/jira-read/entry.py"
    assert any(reader in rule for rule in settings["permissions"]["allow"])
    assert not any("service-actions" in rule for rule in settings["permissions"].get("ask", []))
    for tool in ("codex", "claude"):
        delivered = workspace / ("." + tool) / "service-actions/jira-read"
        assert (delivered / "service_actions/openssl.cnf").is_file()
        assert json.loads((delivered / "config.json").read_text())["plot"] == "example-app"
        assert not list(delivered.glob("*.env"))
        assert delivered.stat().st_mode & 0o777 == 0o555
        for path in delivered.rglob("*"):
            mode = path.stat().st_mode & 0o777
            executable = path.is_dir() or path == delivered / "entry.py"
            assert mode == (0o555 if executable else 0o400 if path.name == "config.json" else 0o444)


def _assert_drift(workspace, env):
    for tool in (".codex", ".claude"):
        for name in ("supervisor.py", "openssl.cnf"):
            target = workspace / tool / "service-actions/jira-read/service_actions" / name
            original = target.read_bytes()
            target.chmod(0o644)
            _command(env, "--check", "example-app", str(workspace), ok=False)
            target.write_bytes(original + b"\n# tampered fixture\n")
            target.chmod(0o444)
            _command(env, "--check", "example-app", str(workspace), ok=False)
            target.chmod(0o644)
            target.write_bytes(original)
            target.chmod(0o444)
            _command(env, "--check", "example-app", str(workspace))


def _assert_manifest(workspace, shape):
    if shape == "directory":
        state_dir = workspace / ".slopmeister-config"
    else:
        state_dir = Path(git(workspace, "rev-parse", "--git-dir").strip()) / "slopmeister-config"
    manifest = json.loads((state_dir / snapshot.DIRECTORY / snapshot.MANIFEST).read_text())
    sources = ROOT / "slopmeister/session/service_actions"
    expected = {
        str(path.relative_to(ROOT)): snapshot.digest(path)
        for path in sources.rglob("*")
        if path.is_file() and "__pycache__" not in path.parts
    }
    assert {name: manifest[name] for name in expected} == expected
    for tool in (".codex", ".claude"):
        delivered = workspace / tool / "service-actions/jira-read"
        assert (delivered / "entry.py").read_bytes() == SHEBANG + (
            sources / "entry.py"
        ).read_bytes()
        for source in (p for p in sources.iterdir() if p.suffix in (".py", ".cnf")):
            if source.name == "entry.py":
                continue
            if source.name == "native_tool.py":
                assert (delivered / source.name).read_bytes() == source.read_bytes()
                continue
            assert (delivered / "service_actions" / source.name).read_bytes() == source.read_bytes()


@pytest.mark.parametrize("shape", ["directory", "worktree"])
def test_installer_snapshots_selected_payload_and_rejects_drift(tmp_path, shape):
    workspace, action, env = _fixture(tmp_path, shape)
    try:
        _command(env, action, "example-app", str(workspace))
        _command(env, "--check", "example-app", str(workspace))
        _assert_payload(workspace)
        _assert_manifest(workspace, shape)
        _assert_drift(workspace, env)
        if shape == "worktree":
            assert not git(workspace, "status", "--porcelain")
    finally:
        unlock_deliveries(tmp_path)


@pytest.mark.parametrize("shape", ["directory", "worktree"])
def test_missing_python_or_curl_refuses_before_directory_or_worktree_delivery(tmp_path, shape):
    workspace, action, env = _fixture(tmp_path, shape)
    try:
        result = _command(
            env,
            action,
            "example-app",
            str(workspace),
            ok=False,
            admission_error=ValueError(
                "selected service action prerequisites are missing before session creation: "
                "/usr/bin/curl; provider was not contacted"
            ),
        )
        assert "before session creation" in result.stderr
        assert "provider was not contacted" in result.stderr
        if shape == "directory":
            assert not workspace.exists()
        else:
            assert not git(workspace, "status", "--porcelain")
            assert not (workspace / ".codex").exists()
            assert not (workspace / ".claude").exists()
    finally:
        unlock_deliveries(tmp_path)


@pytest.mark.parametrize("shape", ["directory", "worktree"])
@pytest.mark.parametrize("selected", ["jira-write", "confluence-write"])
def test_declared_write_prepares_with_native_gates_for_both_tools(tmp_path, shape, selected):
    """Bug: the retired terminal refusal prevents plots from delivering guarded writes."""
    workspace, action, env = _fixture(tmp_path, shape, selected)
    try:
        _command(env, action, "example-app", str(workspace))
        _command(env, "--check", "example-app", str(workspace))
        settings = json.loads((workspace / ".claude/access-settings.json").read_text())
        config = (workspace / ".codex/config.toml").read_text()
        for tool in (".claude", ".codex"):
            entry = workspace / tool / "service-actions" / selected / "entry.py"
            assert entry.is_file() and entry.stat().st_mode & 0o777 == 0o444
            assert entry.with_name("native_tool.py").is_file()
        assert not any("service-actions" in rule for rule in settings["permissions"].get("ask", []))
        assert f"[mcp_servers.{selected.replace('-', '_')}]" in config
        assert "approval_mode" not in config
    finally:
        unlock_deliveries(tmp_path)


def test_named_atlassian_plot_delivers_all_four_selected_actions(tmp_path):
    """Bug: writes work in a synthetic declaration but never reach the actual intended plots."""
    plot = "example-client"
    workspace, action, env = _fixture(tmp_path, "worktree")
    env["PLOT_DECLARATIONS"] = str(ROOT / "plots")
    actions = ("jira-read", "confluence-read", "jira-write", "confluence-write")
    directory = Path(env["HOME"]) / ".config/slopmeister/access" / plot
    directory.mkdir()
    for selected in ("jira-read", "confluence-read"):
        path = directory / (selected + ".json")
        path.write_text(json.dumps(profile(plot) | {"action": selected}))
        path.chmod(0o600)
    try:
        _command(env, action, plot, str(workspace))
        _command(env, "--check", plot, str(workspace))
        for tool in (".claude", ".codex"):
            assert all(
                (workspace / tool / "service-actions" / a / "entry.py").is_file() for a in actions
            )
        rules = (workspace / ".codex/rules/service-actions.rules").read_text()
        config = (workspace / ".codex/config.toml").read_text()
        for selected in actions:
            suffix = "/entry.py" if selected.endswith("-read") else "/native_tool.py"
            assert "/" + selected + suffix in (rules if selected.endswith("-read") else config)
    finally:
        unlock_deliveries(tmp_path)


def _earlier_release(workspace, gate):
    """An earlier release's install, verified by the snapshot that release saved."""
    gate.chmod(0o644)
    gate.write_bytes(b"# earlier release\n")
    gate.chmod(0o444)
    state_file = state_directory(workspace)[0] / "state.json"
    state = json.loads(state_file.read_text())
    state["files"] = files(workspace, state["roots"])
    state_file.write_text(json.dumps(state))


@pytest.mark.parametrize("shape", ["directory", "worktree"])
def test_redispatch_refresh_replaces_an_earlier_release_install(tmp_path, shape):
    """Bug: a redispatch keeps the write gate an earlier release installed, so its tools fail."""
    workspace, action, env = _fixture(tmp_path, shape, "jira-write")
    try:
        _command(env, action, "example-app", str(workspace))
        gate = workspace / ".claude/service-actions/jira-write/service_actions/native_gate.py"
        current = gate.read_bytes()
        _earlier_release(workspace, gate)
        _command(env, "--check", "example-app", str(workspace))
        request = InstallRequest("--check", "example-app", str(workspace), None, [], refresh=True)
        with patch.dict(os.environ, env, clear=True), patch("slopmeister.install.prepare.admit"):
            prepare(request)
        assert gate.read_bytes() == current
        assert gate.stat().st_mode & 0o777 == 0o444
        assert gate.parent.stat().st_mode & 0o777 == 0o555
        _command(env, "--check", "example-app", str(workspace))
        if shape == "worktree":
            assert not git(workspace, "status", "--porcelain")
    finally:
        unlock_deliveries(tmp_path)


def test_failed_refresh_keeps_the_verified_install(tmp_path):
    """Bug: a write error during refresh removes the install and blocks every later redispatch."""
    workspace, action, env = _fixture(tmp_path, "worktree", "jira-write")
    try:
        _command(env, action, "example-app", str(workspace))
        gate = workspace / ".claude/service-actions/jira-write/service_actions/native_gate.py"
        _earlier_release(workspace, gate)
        request = InstallRequest("--check", "example-app", str(workspace), None, [], refresh=True)
        failing = patch("slopmeister.install.workspace.write_file", side_effect=OSError("full"))
        with patch.dict(os.environ, env, clear=True), patch("slopmeister.install.prepare.admit"):
            with failing, pytest.raises(OSError):
                prepare(request)
            assert gate.read_bytes() == b"# earlier release\n"
            assert gate.parent.stat().st_mode & 0o777 == 0o555
            _command(env, "--check", "example-app", str(workspace))
            assert not git(workspace, "status", "--porcelain")
            prepare(request)
        assert b"earlier release" not in gate.read_bytes()
    finally:
        unlock_deliveries(tmp_path)
