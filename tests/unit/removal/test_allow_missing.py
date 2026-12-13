"""Halfway-recovery removal ignores absent tracked files without hiding edits or metadata."""

import pytest

from slopmeister import removal
from slopmeister.errors import SlopmeisterError


def test_clean_allow_missing_ignores_only_absent_working_tree_deletions(tmp_path, monkeypatch):
    """Bug: halfway recovery must ignore missing tracked files without hiding edits or dirs."""
    repo, metadata = tmp_path / "repo", tmp_path / "meta"
    worktree = repo / ".worktrees/scratch-one"
    worktree.mkdir(parents=True)
    metadata.mkdir()
    (worktree / ".git").write_text(f"gitdir: {metadata}\n")
    (worktree / "present.txt").write_text("committed\n")
    status_lines, present_blob = [" D gone.txt"], ["cafebabe"]
    answers = {
        "--show-toplevel": str(worktree),
        "--git-common-dir": str(repo / ".git"),
        "--absolute-git-dir": str(metadata),
        "--show-current": "scratch-one",
        "core.fileMode": "true\n",
        "-v": "h 100644 deadbeef 0\thidden.txt\0h 100644 cafebabe 0\tpresent.txt\0",
    }
    monkeypatch.setattr(
        removal,
        "git",
        lambda root, *args: (
            "\0".join(status_lines) + "\0"
            if "status" in args
            else next((value for key, value in answers.items() if key in args), "")
        ),
    )
    monkeypatch.setattr(removal, "git_input", lambda *args: f"{present_blob[0]}\n".encode())
    assert removal.tracked_changes(worktree) == ["gone.txt", "hidden.txt"]
    assert removal.hidden_changes(worktree, [], {}) == ["hidden.txt"]
    with pytest.raises(SlopmeisterError, match='"gone.txt"'):
        removal.clean(worktree, repo.resolve(), False)
    removal.clean(worktree, repo.resolve(), False, allow_missing=True)
    assert removal.status_entries(worktree, " D present.txt\0", True) == ["present.txt"]
    present_blob[0] = "00000000"
    with pytest.raises(SlopmeisterError, match='"present.txt"'):
        removal.clean(worktree, repo.resolve(), False, allow_missing=True)
    present_blob[0] = "cafebabe"
    status_lines[:] = [" D gone.txt", " M kept.txt", "D  staged.txt"]
    with pytest.raises(SlopmeisterError, match=r'"kept\.txt".*"staged\.txt"'):
        removal.clean(worktree, repo.resolve(), False, allow_missing=True)


def test_tracked_changes_forwards_allow_missing_into_submodules_and_keeps_metadata_guards(
    tmp_path, monkeypatch
):
    """Bug: allow_missing must forward into submodules without dropping roots, files or metadata."""
    worktree, metadata = tmp_path / "wt", tmp_path / "meta"
    sub = worktree / "sub"
    (sub / ".git").mkdir(parents=True)
    (sub / "leaf/.git").mkdir(parents=True)
    metadata.mkdir()
    seen_local, seen_hidden = [], []

    def fake_git(root, *args):
        if "--absolute-git-dir" in args:
            return str(metadata)
        if args == ("ls-files", "-s", "-z") and root in (worktree, sub):
            return "160000 deadbeef 0\tsub\0" if root == worktree else "160000 deadbeef 0\tleaf\0"
        if "status" in args:
            return " D gone.txt\0" if root == worktree else " D subgone.txt\0 M subedit.txt\0"
        return ""

    monkeypatch.setattr(removal, "git", fake_git)
    monkeypatch.setattr(removal, "delivery", lambda path: (["AGENTS.md"], {"AGENTS.md": ["h", 1]}))
    monkeypatch.setattr(
        removal, "unlinked_submodules", lambda path: ["unlinked"] if path == worktree else []
    )
    monkeypatch.setattr(
        removal,
        "local_only",
        lambda root, label="", submodules=False, *, whole=False: (
            seen_local.append((root, label, whole)) or ["local"]
        ),
    )
    monkeypatch.setattr(
        removal,
        "hidden_changes",
        lambda path, roots, files, *, allow_missing=False: (
            seen_hidden.append((path, roots, files, allow_missing)) or []
        ),
    )
    assert removal._changes(worktree, [], {}, worktree) == [
        "gone.txt",
        "unlinked",
        "sub/subgone.txt",
        "sub/subedit.txt",
        "sub/leaf/subgone.txt",
        "sub/leaf/subedit.txt",
        "sub/local",
        "local",
    ]
    seen_local.clear()
    assert removal.tracked_changes(worktree, allow_missing=True) == [
        "unlinked",
        "sub/subedit.txt",
        "sub/leaf/subedit.txt",
        "sub/local",
        "local",
        "local",
    ]
    assert seen_local == [
        (sub / "leaf/.git", "leaf", False),
        (sub / ".git", "sub", False),
        (metadata, "", True),
    ]
    assert seen_hidden[-1] == (worktree, ["AGENTS.md"], {"AGENTS.md": ["h", 1]}, True)
    assert seen_hidden[-2] == (sub, [], {}, True)
