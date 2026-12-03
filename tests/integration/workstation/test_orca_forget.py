"""The cleanup forgets only removed worktrees, never a live one of another worker."""

import json
import sqlite3

from slopmeister.launch import terminal
from slopmeister.workstation import orca
from tests.support.repos import git, scratch_repo


def _store(home, records):
    store = home / orca.STORE["darwin"]
    store.parent.mkdir(parents=True)
    with sqlite3.connect(store) as database:
        database.execute("create table profile_state_documents (domain text, payload text)")
        row = ("worktreeMeta", json.dumps(records))
        database.execute("insert into profile_state_documents values (?, ?)", row)


def test_cleanup_forgets_only_gone_worktrees_git_no_longer_lists(tmp_path, monkeypatch):
    """Bug: the cleanup could forget or touch a live worktree of another worker."""
    monkeypatch.setenv("SLOPMEISTER_PLATFORM", "darwin")
    root = scratch_repo(tmp_path / "repo").resolve()
    for name in ("gone", "held", "live"):
        git(root, "worktree", "add", "-q", "-b", name, f".worktrees/{name}")
    git(root, "worktree", "remove", ".worktrees/gone")
    for path in (root / ".worktrees/held").iterdir():
        path.unlink()
    (root / ".worktrees/held").rmdir()
    home = tmp_path / "home"
    names = (".worktrees/gone", ".worktrees/held", ".worktrees/live", "elsewhere/gone")
    _store(home, {f"repo-1::{root}/{name}": {"hostId": "local"} for name in names})
    forgotten = []
    monkeypatch.setattr(terminal, "repos", lambda: {str(root): "repo-1"})
    monkeypatch.setattr(terminal, "forget", lambda key: forgotten.append(key) or True)
    assert orca.forget_stale(home) == 1
    assert forgotten == [f"repo-1::{root}/.worktrees/gone"]
    assert (root / ".worktrees/live/README.md").is_file()
    listed = git(root, "worktree", "list", "--porcelain")
    assert listed.count("worktree ") == 3 and ".worktrees/gone" not in listed
    assert git(root, "branch", "--list", "gone").strip() == "gone"
