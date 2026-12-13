"""Exercise the installed status entry with a disposable worker and Orca response."""

import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import time

import pytest

from slopmeister.session import context_meter
from tests.integration.install.installer_helpers import prepared
from tests.support.repos import git, scratch_repo


@pytest.fixture
def installed_status(tmp_path):
    session = prepared(tmp_path)
    fake = tmp_path / "orca"
    entry = session.workspace / ".agents/skills/plot-session/scripts/worker_status.py"

    def read(payload, *options):
        fake.write_text("#!/bin/sh\ncat <<'EOF'\n" + json.dumps(payload) + "\nEOF\n")
        fake.chmod(0o700)
        command = [sys.executable, str(entry), "status", "--environment", "local", *options]
        return subprocess.check_output(
            command, env=session.env | {"PLOT_SESSION_ORCA": str(fake)}, cwd=tmp_path, timeout=20
        )

    return read


def test_delivered_status_uses_progress_instead_of_orca_state_age(tmp_path, installed_status):
    now = int(time.time())
    workspace = tmp_path / "worker"
    workspace.mkdir()
    notes = workspace / "worker-NOTES.md"
    notes.touch()
    host_scope = {"hostIds": ["local"], "omittedHostIds": ["paired"]}
    preview = "raw tool input must stay inside the Orca process response"
    agent = {
        "state": "working",
        "updatedAt": now * 1000,
        "hasLivePty": True,
        "prompt": preview,
        "toolInput": preview,
    }
    payload = {
        "ok": True,
        "result": {
            "truncated": False,
            "hostScope": host_scope,
            "worktrees": [
                {
                    "path": str(workspace),
                    "agents": [agent],
                }
            ],
        },
    }
    for minutes in (0, 24):
        stamp = now - minutes * 60
        os.utime(notes, (stamp, stamp))
        result = installed_status(payload)
        assert preview.encode() not in result
        status = json.loads(result)
        assert status["hostScope"] == host_scope
        row = status["workers"][0]
        assert row["state"] == "working"
        assert row["stateMinutes"] == 0
        assert row["progressMinutes"] == minutes


def test_delivered_status_joins_launch_configuration_if_available(tmp_path, installed_status):
    workspace = tmp_path / "worker"
    workspace.mkdir()
    payload = {
        "ok": True,
        "result": {
            "truncated": False,
            "worktrees": [{"path": str(workspace), "agents": [{"state": "working"}]}],
        },
    }
    checkout = tmp_path / "slopmeister"
    producer = checkout / "bin/slopmeister"
    producer.parent.mkdir(parents=True)
    producer.write_text("#!/bin/sh\nexit 2\n")
    producer.chmod(0o700)
    unavailable = json.loads(installed_status(payload, "--slopmeister", str(checkout)))
    assert unavailable["workers"][0]["launchConfiguration"] == "unknown"
    assert unavailable["launchConfigurationMissing"] == []
    orphan = str(tmp_path / "missing-agent")
    sessions = [
        {"workspace": str(workspace), "launchConfiguration": "healthy"},
        {"workspace": orphan, "launchConfiguration": "needs-redispatch"},
    ]
    producer.write_text(
        '#!/bin/sh\n[ "$*" = "account-resume status --json" ] || exit 2\n'
        "cat <<'EOF'\n" + json.dumps({"sessions": sessions}) + "\nEOF\n"
    )
    joined = json.loads(installed_status(payload, "--slopmeister", str(checkout)))
    assert joined["workers"][0]["launchConfiguration"] == "healthy"
    assert joined["launchConfigurationMissing"] == [orphan]


def _wait_past(stamp: int) -> None:
    # The change time comes from a coarse clock, so the next change waits until it moved on.
    while time.time_ns() // 1_000_000 <= stamp + 20:
        time.sleep(0.01)


def test_activity_counts_head_and_files_but_not_ignored_or_linked_data(tmp_path):
    workspace = scratch_repo(tmp_path / "worker")
    (workspace / ".gitignore").write_text("ignored.txt\n")
    git(workspace, "add", ".")
    git(workspace, "-c", "core.logAllRefUpdates=true", "commit", "-qm", "Fixture")
    ignored = workspace / "ignored.txt"
    ignored.touch()
    outside = tmp_path / "outside.txt"
    outside.touch()
    (workspace / "linked.txt").symlink_to(outside)
    entry = "slopmeister.session.worker_status"
    command = [sys.executable, "-B", "-m", entry, "activity", str(workspace)]

    def work_at():
        return json.loads(subprocess.check_output(command, timeout=20))[str(workspace)]["workAt"]

    baseline = work_at()
    # Ignored data and the data a link leads to are not work.
    _wait_past(baseline)
    ignored.write_text("ignored\n")
    outside.write_text("elsewhere\n")
    assert work_at() == baseline
    # The reflog dates a commit in whole seconds, so the commit waits for the next second.
    _wait_past(baseline // 1000 * 1000 + 1000)
    empty = "commit", "-q", "--allow-empty", "-m", "Move HEAD"
    git(workspace, "-c", "core.logAllRefUpdates=true", *empty)
    moved = work_at()
    assert moved > baseline and moved % 1000 == 0
    _wait_past(moved)
    (workspace / "untracked.txt").touch()
    assert work_at() > moved


def _write_meter_reader(home: Path, workspace: str, count: int) -> None:
    row = {
        "client": "claude",
        "workspace": workspace,
        "model": "example-model",
        "context": {"current": 1, "peak": 2, "window": 10},
        "compactions": {"count": count},
    }
    meter = dict(schema=1, available=True, complete=True, live=True, malformed=0, sessions=[row])
    reader = home / context_meter.FOLDERS[0] / context_meter.PLUGIN / "1.0.0/src/reader.mjs"
    reader.parent.mkdir(parents=True)
    reader.write_text(f"console.log({json.dumps(json.dumps(meter))})\n")


def test_delivered_status_explains_missing_node_on_stderr(tmp_path):
    """Bug: plain ssh omits Homebrew from PATH, leaving compactions silently unknown."""
    session = prepared(tmp_path)
    workspace = tmp_path / "worker"
    workspace.mkdir()
    _write_meter_reader(Path(session.env["HOME"]), workspace.name, 2)
    agent = {"agentType": "claude", "hasLivePty": True}
    payload = {
        "ok": True,
        "result": {"truncated": False, "worktrees": [{"path": str(workspace), "agents": [agent]}]},
    }
    fake = tmp_path / "orca"
    fake.write_text(f"#!/bin/sh\nprintf '%s\\n' '{json.dumps(payload)}'\n")
    fake.chmod(0o700)
    entry = session.workspace / ".agents/skills/plot-session/scripts/worker_status.py"
    command = [sys.executable, str(entry), "status", "--environment", "local"]
    base_env = session.env | {"PLOT_SESSION_ORCA": str(fake)}

    with_node = subprocess.run(
        command, env=base_env, cwd=tmp_path, capture_output=True, text=True, timeout=20, check=True
    )
    assert with_node.stderr == ""
    assert json.loads(with_node.stdout)["workers"][0]["compactions"] == 2

    no_node_bin = tmp_path / "no-node-bin"
    no_node_bin.mkdir()
    assert shutil.which("node", path=str(no_node_bin)) is None
    without_node = subprocess.run(
        command,
        env=base_env | {"PATH": str(no_node_bin)},
        cwd=tmp_path,
        capture_output=True,
        text=True,
        timeout=20,
        check=True,
    )
    parsed = json.loads(without_node.stdout)
    assert list(parsed) == ["host", "hostScope", "workers", "launchConfigurationMissing"]
    assert parsed["workers"][0]["compactions"] == "unknown"
    lines = without_node.stderr.splitlines()
    assert len(lines) == 1 and "node" in lines[0] and "--environment <host>" in lines[0]
