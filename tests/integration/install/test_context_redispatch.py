"""Fresh workers must execute the fixed context check for either native tool."""

import json
from pathlib import Path
import subprocess
import sys

import pytest

from slopmeister.session import context_meter, launch_identity
from tests.integration.install.installer_helpers import prepared

SESSION = "00000000-0000-4000-8000-000000000001"
TOOLS = [(".agents", "codex"), (".claude", "claude")]


def _compacted(home: Path, workspace: Path, tool: str, session: str) -> None:
    """Record a launched session the Context Meter shows with three compactions."""
    launch_identity.write(workspace, (workspace.name, tool, session))
    # Identity has its own home route, independent of the install subprocess environment.
    destination = home / ".local/state/slopmeister/launch" / launch_identity.path(workspace).name
    destination.parent.mkdir(parents=True, exist_ok=True)
    destination.write_bytes(launch_identity.path(workspace).read_bytes())
    destination.chmod(0o600)
    # The installed check reads compactions only through the Context Meter's reader.
    row = {
        "client": tool,
        "sessionId": session,
        "workspace": workspace.name,
        "model": "example-model",
        "context": {"current": 1, "peak": 2, "window": 10},
        "compactions": {"count": 3},
    }
    meter = dict(schema=1, available=True, complete=True, live=True, malformed=0, sessions=[row])
    reader = home / context_meter.FOLDERS[0] / context_meter.PLUGIN / "1.0.0/src/reader.mjs"
    reader.parent.mkdir(parents=True)
    reader.write_text(f"console.log({json.dumps(json.dumps(meter))})\n")


@pytest.mark.parametrize("native,tool", TOOLS)
def test_installed_context_check_uses_snapshot_and_suppresses_duplicate(tmp_path, native, tool):
    world = prepared(tmp_path)
    world.env.pop("CODEX_THREAD_ID", None)
    workspace = world.workspace
    home = Path(world.env["HOME"])
    _compacted(home, workspace, tool, SESSION)
    entry = workspace / native / "skills/plot-session/scripts/context_redispatch.py"
    skill = (workspace / native / "skills/plot-session/SKILL.md").read_text()
    assert f"python3 {native}/skills/plot-session/scripts/context_redispatch.py inspect" in skill
    assert "{{TOOL:" not in skill
    arguments = [
        sys.executable,
        str(entry),
        "inspect",
        "--workspace",
        str(workspace),
        "--questions-clear",
        "--windows-clear",
    ]
    result = subprocess.run(arguments, env=world.env, text=True, capture_output=True, check=True)
    assert json.loads(result.stdout)["action"] == "request"
    (workspace / f"{workspace.name}-NOTES.md").write_text(
        f"- Context redispatch request: {SESSION}\n- Context recovery owner: host:local\n"
    )
    duplicate = subprocess.run(arguments, env=world.env, text=True, capture_output=True, check=True)
    assert json.loads(duplicate.stdout)["action"] == "already-requested"
    (workspace / f"{workspace.name}-NOTES.md").write_text(
        f"Context redispatch request: {SESSION}\n"
    )
    ownerless = subprocess.run(arguments, env=world.env, text=True, capture_output=True, check=True)
    assert json.loads(ownerless.stdout)["action"] == "fix-notes"
    assert 'SNAPSHOT = ""' not in entry.read_text()
    for agreement in ("AGENTS.md", "CLAUDE.md"):
        assert "Before every worker turn ends" in (workspace / agreement).read_text()


def test_context_meter_bounded_capture_times_out_cleanly(tmp_path, monkeypatch):
    """Slow Context Meter reader processes hit the bounded timeout and return None."""
    slow = tmp_path / "slow.mjs"
    slow.write_text("setTimeout(() => console.log('{}'), 5000);\n")
    monkeypatch.setattr(context_meter, "reader", lambda _home: slow)
    assert context_meter.read(None, timeout=0.1) is None
