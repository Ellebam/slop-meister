from pathlib import Path

from slopmeister import companions
from slopmeister.slots import allocation


def slot_identity(tmp_path, monkeypatch, worktree_slot=1):
    monkeypatch.setattr(companions, "check_companions", lambda *_: (frozenset(), frozenset()))
    monkeypatch.setattr(companions, "remove_companions", lambda *_: None)
    text = f"SLOT={worktree_slot}\nSLOT_TARGET=scratch\nSLOT_NAME=scratch-one\n"
    worktree = tmp_path / "repo/.worktrees/scratch-one"
    state = tmp_path / "slots/scratch-slot1"
    worktree.mkdir(parents=True)
    state.mkdir(parents=True)
    (worktree / allocation.ALLOCATION).write_text(text)
    (state / allocation.ALLOCATION).write_text(text.replace(f"SLOT={worktree_slot}", "SLOT=1"))
    monkeypatch.setenv("SLOT_STATE_DIR", str(tmp_path / "slots"))
    return worktree


def claim(worktree: Path, data: Path, *, compose=True) -> allocation.Claim:
    live = allocation.Live("scratch", 1, "scratch-one", worktree)
    manifest = worktree / "docker/compose.yml" if compose else None
    return allocation.Claim(live, data, manifest, {})
