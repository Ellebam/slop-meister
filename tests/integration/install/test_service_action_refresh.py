"""A redispatch refresh of the service-action install survives a failed staging step."""

import fcntl
from pathlib import Path
import threading
import time

import pytest

from slopmeister.install import workspace


def test_a_failed_staging_step_keeps_both_installs_for_the_next_retry(tmp_path, monkeypatch):
    """Bug: staging moves the Codex install away, a full disk stops the Claude step, and the
    rollback deletes the Claude install or loses the Codex one, so no retry can repair it."""
    repo, state = tmp_path / "repo", tmp_path / "state"
    state.mkdir()
    (state / "state.json").write_text('{"files": {}}')
    for native in (".codex", ".claude"):
        (repo / native / "service-actions/jira-read").mkdir(parents=True)
        (repo / native / "service-actions/jira-read/entry.py").write_text(native + " old\n")
    workspace.lock_service_actions(repo, True)
    staged = repo / workspace.SCRATCH / "service-actions-refresh/.claude"
    mkdir = Path.mkdir

    def full(path, *args, **kwargs):
        if path == staged:
            raise OSError(28, "No space left on device")
        return mkdir(path, *args, **kwargs)

    monkeypatch.setattr(Path, "mkdir", full)
    with pytest.raises(OSError):
        workspace.refresh_service_actions(repo, state, {})
    for native in (".codex", ".claude"):
        entry = repo / native / "service-actions/jira-read/entry.py"
        assert entry.read_text() == native + " old\n"
        assert (repo / native / "service-actions").stat().st_mode & 0o777 == 0o555
    monkeypatch.setattr(Path, "mkdir", mkdir)
    new = {
        f"{native}/service-actions/jira-read/entry.py": (b"new\n", 0o644)
        for native in (".codex", ".claude")
    }
    workspace.refresh_service_actions(repo, state, new)
    assert (repo / ".claude/service-actions/jira-read/entry.py").read_text() == "new\n"


def test_a_waiting_refresh_leaves_the_staged_copies_of_a_running_one(tmp_path):
    """Bug: a second refresh clears the shared staging folder before it takes the lock, so a
    failing first refresh has no copies left to restore."""
    repo, state = tmp_path / "repo", tmp_path / "state"
    state.mkdir()
    (state / "state.json").write_text('{"files": {}}')
    copy = repo / workspace.SCRATCH / "service-actions-refresh/.claude/service-actions/entry.py"
    copy.parent.mkdir(parents=True)
    copy.write_text("old\n")
    with (state / "repositories.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        waiting = threading.Thread(target=workspace.refresh_service_actions, args=(repo, state, {}))
        waiting.start()
        time.sleep(0.5)
        assert copy.read_text() == "old\n"
    waiting.join(timeout=30)
    assert not waiting.is_alive() and not copy.exists()


def test_a_linked_staging_path_refuses_before_it_changes_outside_modes(tmp_path):
    """Bug: a worker linked the staging path to another folder, and the refresh cleanup opened
    that folder's private directories to other users before removal refused the link."""
    repo, state, outside = tmp_path / "repo", tmp_path / "state", tmp_path / "outside"
    state.mkdir()
    (state / "state.json").write_text('{"files": {}}')
    (outside / "private").mkdir(parents=True, mode=0o700)
    (outside / "private").chmod(0o700)
    (repo / workspace.SCRATCH).mkdir(parents=True)
    (repo / workspace.SCRATCH / "service-actions-refresh").symlink_to(outside)
    with pytest.raises(ValueError, match="symlinked configuration path"):
        workspace.refresh_service_actions(repo, state, {})
    assert (outside / "private").stat().st_mode & 0o777 == 0o700
