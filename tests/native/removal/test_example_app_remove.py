"""A recorded stand-in worker proves self-cleanup leaves no live descendants or worktree."""

import json
from pathlib import Path
import subprocess

import pytest

from tests.support.fakes import fake_binary
from tests.support.removal_process import (
    ORCA,
    REPORT,
    WORKER,
    _ps,
    _stop_owned,
    _until,
    _worker,
    _world,
)
from tests.support.repos import git


@pytest.mark.xdist_group("workspace-removal-processes")
def test_self_removes_the_owned_worker_and_descendants_but_keeps_a_neighbour(tmp_path):
    """Bug: cleanup died with the worker, left ghosts, or stopped a sibling or foreign caller."""
    repo, path, env, other = _world(tmp_path)
    neighbour = _worker(other, env, "read")
    worker = _worker(path, env, WORKER)
    try:
        for flags in (["--force"], ["--self"]):
            refused = subprocess.run(
                [env["CLI"], "workspace-remove", str(path), *flags],
                cwd=repo,
                env=env,
                capture_output=True,
                text=True,
                timeout=30,
            )
            assert refused.returncode != 0 and path.exists(), refused.stdout + refused.stderr
        Path(env["GO"]).touch()
        logs = Path(env["PLOT_SESSION_STATE_DIR"])
        _until(lambda: any("workspace removed:" in p.read_text() for p in logs.glob("*.log")))
        assert not path.exists() and str(path) not in git(repo, "worktree", "list")
        assert worker.wait(timeout=30) is not None and neighbour.poll() is None
        assert _ps(int(Path(env["CHILD"]).read_text()), "stat=") in ("", "Z")
        assert "cleanup pending" in Path(env["OUT"]).read_text()
        assert all(p.stat().st_mode & 0o077 == 0 for p in logs.glob("*.log"))
        assert Path(env["OUT"]).read_text().startswith(REPORT)
        assert all(p.read_text().startswith(REPORT) for p in logs.glob("*.log"))
    finally:
        _stop_owned(worker, neighbour, env)


def _directory_session(tmp_path, env):
    """A launched directory session with its saved plot and the tab its launcher recorded."""
    session = tmp_path / "sessions/desk"
    (session / ".slopmeister-config").mkdir(parents=True)
    (session / ".slopmeister-config/state.json").write_text(json.dumps({"plot": "example-notes"}))
    (session / "desk-NOTES.md").write_text("retain this decision\n")
    logs = Path(env["PLOT_SESSION_STATE_DIR"])
    logs.mkdir()
    (logs / "desk.orca").write_text("term_fixture\n")
    env.update(
        WORKSPACE=str(session),
        PLOT_SESSION_ROOT=str(session.parent),
        PLOT_SESSION_ORCA=str(fake_binary(tmp_path / "bin", "orca", ORCA)),
        CLOSED=str(tmp_path / "closed"),
        DROPPED=str(tmp_path / "dropped"),
        # The launcher opens a directory session's tab in its own resolved folder.
        TAB=str(session.resolve()),
    )
    return session, logs


@pytest.mark.xdist_group("workspace-removal-processes")
@pytest.mark.parametrize("stop_only", [False, True])
def test_directory_session_ends_itself_and_closes_its_terminal(tmp_path, stop_only):
    """Bug: a directory session cannot end itself, or its tab is sought under the wrong path."""
    repo, _, env, other = _world(tmp_path)
    session, logs = _directory_session(tmp_path, env)
    flags = ["--self", "--stop-only", "--"] if stop_only else ["--self", "--"]
    done = "session stopped; workspace kept:" if stop_only else "workspace removed:"
    neighbour = _worker(other, env, "read")
    worker = _worker(session, env, WORKER.replace("--self --", " ".join(flags)))
    try:
        refused = subprocess.run(
            [env["CLI"], "workspace-remove", *flags, str(session)],
            cwd=repo,
            env=env,
            capture_output=True,
            text=True,
            timeout=30,
        )
        assert refused.returncode != 0 and "--self requires the calling worker" in refused.stderr
        assert not Path(env["CLOSED"]).exists() and worker.poll() is None
        Path(env["GO"]).touch()
        _until(lambda: any(done in p.read_text() for p in logs.glob("*.log")))
        assert worker.wait(timeout=30) is not None and neighbour.poll() is None
        assert _ps(int(Path(env["CHILD"]).read_text()), "stat=") in ("", "Z")
        assert Path(env["CLOSED"]).read_text() == "term_fixture\n"
        assert (session / "desk-NOTES.md").exists() is stop_only
        assert Path(env["DROPPED"]).exists() is not stop_only
        assert not (logs / "desk.orca").exists()
        assert all(p.read_text().startswith(REPORT) for p in logs.glob("*.log"))
    finally:
        _stop_owned(worker, neighbour, env)
