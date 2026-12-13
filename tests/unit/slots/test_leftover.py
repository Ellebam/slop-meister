"""A leftover directory is guarded, and a failed removal keeps the state a rerun needs."""

from pathlib import Path
import stat
import subprocess

import pytest

from slopmeister.errors import SlopmeisterError
from slopmeister.slots import allocation, down, leftover, rollback
from slopmeister.threads import occupants
from tests.support.slot_claims import claim, slot_identity

FORCED = down.Request("repo", "scratch", "scratch-one", True, "1")


def _slot(tmp_path, monkeypatch, output: str = "", code: int = 0) -> Path:
    """A scratch slot whose every subprocess returns the given result."""
    monkeypatch.setenv("PLOT_SESSION_STATE_DIR", str(tmp_path / "launcher"))
    worktree = slot_identity(tmp_path, monkeypatch)
    monkeypatch.chdir(tmp_path)
    monkeypatch.setattr(allocation, "definition", lambda target: {"ports": {"WEB": 4000}})
    monkeypatch.setattr(allocation, "main_root", lambda repo: tmp_path / "repo")
    result = subprocess.CompletedProcess([], code, output, output)
    monkeypatch.setattr(allocation, "run", lambda argv, **kwargs: result)
    monkeypatch.setattr(occupants, "census", lambda root: [])
    return worktree


def test_down_refuses_a_leftover_that_a_worker_occupies(tmp_path, monkeypatch):
    """Bug: a directory Git let go of was deleted under a running worker."""
    worktree = _slot(tmp_path, monkeypatch)
    worker = occupants.Process(42, "claude", "??", "birth", str(worktree), True, False)
    monkeypatch.setattr(occupants, "census", lambda root: [worker])
    (worktree / allocation.ALLOCATION).unlink()
    with pytest.raises(SlopmeisterError, match="worker still occupies"):
        down._release(FORCED)
    assert worktree.is_dir() and (tmp_path / "slots/scratch-slot1").is_dir()


def test_down_keeps_a_worktree_and_its_state_when_git_refuses(tmp_path, monkeypatch):
    """Bug: the fallback wiped a worktree Git refused to remove, or lost the rerun's state."""
    worktree = _slot(tmp_path, monkeypatch)
    (worktree / ".git").write_text("gitdir: elsewhere\n")
    refusal = "fatal: cannot remove a locked working tree"

    def run(argv, **kwargs):
        code = 128 if "remove" in argv else 0
        output = f"worktree {worktree}\0\0" if "list" in argv else ""
        return subprocess.CompletedProcess(argv, code, output, refusal)

    monkeypatch.setattr(allocation, "run", run)
    monkeypatch.setattr(down, "_context", lambda request: ({}, tmp_path / "repo", worktree, 1))
    with pytest.raises(SlopmeisterError, match="locked working tree"):
        down._release(FORCED)
    assert (worktree / allocation.ALLOCATION).is_file()
    assert (tmp_path / "slots/scratch-slot1" / allocation.ALLOCATION).is_file()


def test_failed_deletion_names_the_rerun_that_then_finishes(tmp_path, monkeypatch):
    """Bug: teardown ended with 'git failed', the state was gone and no rerun could finish."""
    worktree = _slot(tmp_path, monkeypatch)
    (worktree / allocation.ALLOCATION).unlink()
    (worktree / "stuck").write_text("cache")
    state = tmp_path / "slots/scratch-slot1"

    def refuse(root):
        raise PermissionError(13, "Permission denied", str(root / "stuck"))

    with monkeypatch.context() as patched:
        patched.setattr(leftover, "remove_tree", refuse)
        with pytest.raises(SlopmeisterError) as refusal:
            down._release(FORCED)
    message = str(refusal.value)
    assert str(worktree / "stuck") in message and "Permission denied" in message
    rerun = f"task slot:down -- {tmp_path / 'repo'} scratch scratch-one --slot 1 --force"
    assert message.endswith(f"run: {rerun}")
    assert worktree.is_dir() and state.is_dir()
    assert down._release(FORCED) == 0
    assert not worktree.exists() and not state.exists()


def test_removal_never_unlocks_the_directory_above_the_worktree(tmp_path, monkeypatch):
    """Bug: removal made a directory outside the worktree writable to finish the deletion."""
    worktree = _slot(tmp_path, monkeypatch, "fatal: not a working tree", 128)
    (worktree / allocation.ALLOCATION).unlink()
    old_run = allocation.run
    monkeypatch.setattr(
        allocation,
        "run",
        lambda argv, **kwargs: (
            subprocess.CompletedProcess(argv, 0, "", "")
            if "list" in argv
            else old_run(argv, **kwargs)
        ),
    )
    worktree.parent.chmod(0o555)
    try:
        with pytest.raises(SlopmeisterError, match="not fully removed"):
            leftover.remove(worktree, "rerun")
        assert stat.S_IMODE(worktree.parent.stat().st_mode) == 0o555 and worktree.is_dir()
    finally:
        worktree.parent.chmod(0o755)


def test_git_inventory_keeps_a_locked_worktree_without_its_git_link(tmp_path, monkeypatch):
    """Bug: the link-only check deleted a locked directory while Git still registered it."""
    worktree = _slot(tmp_path, monkeypatch)

    def run(argv, **kwargs):
        if "list" in argv:
            return subprocess.CompletedProcess(argv, 0, f"worktree {worktree}\0locked\0", "")
        return subprocess.CompletedProcess(argv, 128, "", "fatal: locked working tree")

    monkeypatch.setattr(allocation, "run", run)
    with pytest.raises(SlopmeisterError, match="locked working tree"):
        leftover.remove(worktree, "rerun")
    assert worktree.is_dir()


def test_forget_unregisters_its_stand_in_even_when_orca_deleted_only_the_directory(
    tmp_path, monkeypatch
):
    """Bug: a half-failed Orca removal left the stand-in registered and every retry refused."""
    calls = []
    done = subprocess.CompletedProcess([], 0, "", "")
    monkeypatch.setattr(allocation, "run", lambda argv, **kwargs: calls.append(argv) or done)
    monkeypatch.setattr(leftover.terminal, "forget", lambda key: False)
    worktree = tmp_path / ".worktrees/gone"
    assert not leftover.forget(worktree, tmp_path, "r1")
    assert calls[-1] == ["git", "-C", str(tmp_path), "worktree", "remove", "--force", str(worktree)]


def test_slot_release_deletes_the_saved_inbox_of_its_worker(tmp_path, monkeypatch):
    """Bug: the saved inbox of every ended worker stayed in the launcher state for good."""
    worktree = _slot(tmp_path, monkeypatch)
    (worktree / allocation.ALLOCATION).unlink()
    state = tmp_path / "launcher"
    state.mkdir()
    (state / "scratch-one.command").write_text(f"cd {worktree} && exec tool\n")
    (state / "scratch-one.run").write_text("run_old\n")
    assert down._release(FORCED) == 0
    assert not (state / "scratch-one.run").exists()


def test_worktree_removal_uses_remove_timeout_while_other_commands_keep_default(
    tmp_path, monkeypatch
):
    """Bug: deleting a large workspace was stopped by the 90-second command limit."""
    worktree = _slot(tmp_path, monkeypatch)
    seen = []

    def run(argv, **kwargs):
        seen.append((argv, kwargs))
        code = 128 if "remove" in argv else 0
        return subprocess.CompletedProcess(argv, code, "", "")

    monkeypatch.setattr(allocation, "run", run)
    expected = ["git", "-C", str(tmp_path / "repo"), "worktree", "remove", "--force", str(worktree)]
    leftover.remove(worktree, "rerun")
    assert seen[0] == (
        expected,
        {"capture": True, "ok": False, "timeout": allocation.REMOVE_TIMEOUT},
    )
    assert allocation.REMOVE_TIMEOUT > allocation.COMMAND_TIMEOUT
    assert "timeout" not in seen[1][1]
    seen.clear()
    worktree.mkdir(parents=True)
    rollback.run(claim(worktree, tmp_path / "slots/scratch-slot1", compose=False), "")
    assert seen[0] == (expected, {"ok": False, "timeout": allocation.REMOVE_TIMEOUT})
    assert "timeout" not in seen[1][1]


def test_run_distinguishes_timeout_from_start_failure_and_keeps_default_limit(monkeypatch):
    """Bug: timeout and start failure shared 'cannot run', hiding why git stopped."""
    calls = []

    def timed_out(argv, **kwargs):
        calls.append(kwargs)
        raise subprocess.TimeoutExpired(argv, kwargs["timeout"])

    monkeypatch.setattr(allocation.subprocess, "run", timed_out)
    with pytest.raises(SlopmeisterError, match=r"^git timed out after 90s$"):
        allocation.run(["/usr/bin/git", "status"])
    with pytest.raises(SlopmeisterError, match=r"^git timed out after 600s$"):
        allocation.run(["/usr/bin/git", "worktree", "remove"], timeout=allocation.REMOVE_TIMEOUT)
    assert calls == [
        {"capture_output": False, "text": True, "timeout": 90},
        {"capture_output": False, "text": True, "timeout": 600},
    ]
    monkeypatch.setattr(
        allocation.subprocess,
        "run",
        lambda argv, **kwargs: (_ for _ in ()).throw(
            FileNotFoundError(2, "No such file or directory", argv[0])
        ),
    )
    with pytest.raises(SlopmeisterError, match=r"^cannot start git:.*No such file"):
        allocation.run(["/usr/bin/git", "status"])
    monkeypatch.setattr(
        allocation.subprocess,
        "run",
        lambda argv, **kwargs: subprocess.CompletedProcess(argv, 1, "", "boom\n"),
    )
    with pytest.raises(SlopmeisterError, match=r"^git failed$"):
        allocation.run(["/usr/bin/git", "status"])
    with pytest.raises(SlopmeisterError, match=r"^boom$"):
        allocation.run(["/usr/bin/git", "status"], capture=True)


def _halfway_worktree(tmp_path, monkeypatch):
    worktree = _slot(tmp_path, monkeypatch)
    monkeypatch.setattr(down.claimed, "refuse", lambda path: None)
    (worktree / ".git").write_text("gitdir: elsewhere\n")
    (worktree / allocation.ALLOCATION).unlink()
    record = {"allocation": allocation.ALLOCATION, "plot": "scratch"}

    def read_record(path):
        assert path == worktree
        return record

    monkeypatch.setattr(down.repositories, "read", read_record)
    return worktree, tmp_path / "slots/scratch-slot1"


def test_halfway_recovery_refuses_occupant_missing_slot_and_self(tmp_path, monkeypatch):
    """Bug: halfway recovery must keep occupant, --slot and --self guards."""
    worktree, state = _halfway_worktree(tmp_path, monkeypatch)
    worker = occupants.Process(42, "claude", "??", "birth", str(worktree), True, False)
    monkeypatch.setattr(occupants, "census", lambda root: [worker])
    with pytest.raises(SlopmeisterError, match="worker still occupies"):
        down._release(down.Request("repo", "scratch", "scratch-one", False, "1"))
    assert worktree.is_dir() and state.is_dir()

    monkeypatch.setattr(occupants, "census", lambda root: [])
    for request in (
        down.Request("repo", "scratch", "scratch-one", False, ""),
        down.Request("repo", "scratch", "scratch-one", False, "1", own=True),
    ):
        with pytest.raises(SlopmeisterError, match=r"carries no \.slot\.env"):
            down._worktree_slot(request, tmp_path / "repo", worktree)


def test_halfway_recovery_requires_a_matching_launch_record(tmp_path, monkeypatch):
    """Bug: halfway recovery must refuse missing, unreadable, wrong-plot and non-slot records."""
    worktree, state = _halfway_worktree(tmp_path, monkeypatch)
    record = down.repositories.read(worktree)
    for plot, entry in (("other", allocation.ALLOCATION), ("scratch", None)):
        record.update(plot=plot, allocation=entry)
        with pytest.raises(SlopmeisterError, match="for this plot"):
            down._worktree_slot(FORCED, tmp_path / "repo", worktree)
        assert worktree.is_dir() and state.is_dir()
    for failure in (
        FileNotFoundError("missing"),
        ValueError("saved repository location differs"),
        subprocess.CalledProcessError(128, ["git"]),
    ):
        monkeypatch.setattr(
            down.repositories, "read", lambda path, exc=failure: (_ for _ in ()).throw(exc)
        )
        with pytest.raises(SlopmeisterError, match="has no valid slot record"):
            down._worktree_slot(FORCED, tmp_path / "repo", worktree)
        assert worktree.is_dir() and state.is_dir()


def test_halfway_recovery_refuses_missing_or_symlinked_state(tmp_path, monkeypatch):
    """Bug: halfway recovery must refuse missing or symlinked slot state."""
    worktree, state = _halfway_worktree(tmp_path, monkeypatch)
    request = down.Request("repo", "scratch", "scratch-one", False, "1")
    real = (state / allocation.ALLOCATION).read_text()
    outside = tmp_path / "outside.env"
    outside.write_text(real)
    (state / allocation.ALLOCATION).unlink()
    with pytest.raises(SlopmeisterError, match=r"carries no \.slot\.env"):
        down._worktree_slot(request, tmp_path / "repo", worktree)
    (state / allocation.ALLOCATION).symlink_to(outside)
    with pytest.raises(SlopmeisterError, match="is a symlink"):
        down._worktree_slot(request, tmp_path / "repo", worktree)
    (state / allocation.ALLOCATION).unlink()
    state.rmdir()
    outside_dir = tmp_path / "outside-slot"
    outside_dir.mkdir()
    (outside_dir / allocation.ALLOCATION).write_text(real)
    state.symlink_to(outside_dir, target_is_directory=True)
    with pytest.raises(SlopmeisterError, match="is a symlink"):
        down._worktree_slot(request, tmp_path / "repo", worktree)


def test_halfway_recovery_passes_allow_missing_and_refuses_non_file_env(tmp_path, monkeypatch):
    """Bug: halfway recovery must pass allow_missing and refuse a directory at .slot.env."""
    worktree, _ = _halfway_worktree(tmp_path, monkeypatch)
    request = down.Request("repo", "scratch", "scratch-one", False, "1")
    cleaned, walked = [], []
    monkeypatch.setattr(down, "clean", lambda *args, **kwargs: cleaned.append((args, kwargs)))
    monkeypatch.setattr(down, "nested", lambda *args, **kwargs: walked.append((args, kwargs)))
    assert down._worktree_slot(request, tmp_path / "repo", worktree) == 1
    assert cleaned == [((worktree, (tmp_path / "repo").resolve(), False), {"allow_missing": True})]
    assert walked == [((worktree, frozenset(), False, frozenset()), {"allow_missing": True})]
    (worktree / allocation.ALLOCATION).mkdir()
    with pytest.raises(SlopmeisterError, match=r"carries no \.slot\.env"):
        down._worktree_slot(request, tmp_path / "repo", worktree)
