"""Workspace removal deletes that workspace's check runs without a live owner and no other run."""

import json
from pathlib import Path
import subprocess
import sys

from tests.integration.install.installer_helpers import environment, install

# Holds the owner lock like a live review process, then reports that it holds it.
HOLDER = (
    "import fcntl, sys, time; f = open(sys.argv[1]); fcntl.flock(f, fcntl.LOCK_EX); "
    "print(1, flush=True); time.sleep(60)"
)


def _runs(env, workspace: Path) -> Path:
    """Seed runs of each kind, return the checks root."""
    checks = Path(env["XDG_STATE_HOME"]) / "slopmeister/checks"
    for name, owner in (("own", workspace), ("other", workspace.parent / "other")):
        (checks / f"run-{name}").mkdir(parents=True)
        (checks / f"run-{name}/finished").write_text(str(owner))
    (checks / "run-unfinished/evidence").mkdir(parents=True)
    linked = checks / "run-linked"
    linked.mkdir()
    (checks / "owner").write_text(str(workspace))
    (linked / "finished").symlink_to(checks / "owner")
    return checks


def test_worktree_removal_deletes_only_its_finished_check_runs(workspace, invoke, tmp_path):
    """Bug: each finished check run stayed behind, and the operator removed it by hand."""
    _, worktree, env = workspace
    env["XDG_STATE_HOME"] = str(tmp_path / "state")
    checks = _runs(env, worktree.resolve())
    result = invoke(worktree)
    assert result.returncode == 0, result.stderr
    assert sorted(p.name for p in checks.glob("run-*")) == [
        "run-linked",
        "run-other",
        "run-unfinished",
    ]


def test_directory_session_removal_deletes_its_finished_check_runs(workspace, invoke, tmp_path):
    _, _, env = workspace
    env["XDG_STATE_HOME"] = str(tmp_path / "state")
    session = Path(env["PLOT_SESSION_ROOT"]) / "notes"
    install(environment(tmp_path), "--directory", "example-notes", str(session))
    (session / "notes-NOTES.md").touch()
    checks = _runs(env, session.resolve())
    result = invoke(session)
    assert result.returncode == 0 and not session.exists(), result.stderr
    assert not (checks / "run-own").exists() and (checks / "run-other").is_dir()


def _live(command: list[str], **options) -> subprocess.Popen:
    process = subprocess.Popen(command, stdout=subprocess.PIPE, text=True, **options)
    assert process.stdout.readline().strip() == "1"
    return process


def test_removal_deletes_a_kept_checkout_without_owner_and_keeps_live_runs(
    workspace, invoke, tmp_path
):
    """Bug: a check that kept its checkout wrote no record, so its run stayed forever."""
    _, worktree, env = workspace
    env["XDG_STATE_HOME"] = str(tmp_path / "state")
    checks = Path(env["XDG_STATE_HOME"]) / "slopmeister/checks"
    for name in ("kept", "locked", "inside", "leased"):
        (checks / f"run-{name}/checkout").mkdir(parents=True)
        (checks / f"run-{name}/owner").write_text(str(worktree.resolve()))
    lease = Path(env["SLOT_STATE_DIR"]) / "code-slot1"
    lease.mkdir(parents=True)
    record = {"run": str(checks.resolve() / "run-leased"), "repository": "/r", "target": "code",
              "name": "w", "slot": 1}  # fmt: skip
    (lease / "tester.json").write_text(json.dumps(record))
    locked = _live([sys.executable, "-c", HOLDER, str(checks / "run-locked/owner")])
    inside = _live(["sh", "-c", "echo 1; exec sleep 60"], cwd=checks / "run-inside/checkout")
    try:
        result = invoke(worktree)
    finally:
        for process in (locked, inside):
            process.kill()
            process.wait()
    assert result.returncode == 0, result.stderr
    assert sorted(p.name for p in checks.glob("run-*")) == [
        "run-inside",
        "run-leased",
        "run-locked",
    ]
    assert "live owner" in result.stderr and "a process uses it" in result.stderr
    assert "task slot:down -- /r code w --slot 1" in result.stderr
