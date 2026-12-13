"""Public slot teardown removes read-only content and releases a directory Git let go of."""

import json
from pathlib import Path
import re
import shlex
import stat
import subprocess

from slopmeister import workspace_removal
from slopmeister.slots import allocation
from tests.support.repos import git, scratch_repo
from tests.support.slot_commands import _task, _world

NAME = "slopmeister-one"
IDENTITY = f"SLOT=1\nSLOT_TARGET=slopmeister\nSLOT_NAME={NAME}\n"


def _readonly_tree(directory: Path, outside: Path) -> None:
    """What a Go module cache leaves: files and directories without owner write permission."""
    cache = directory / "tmp/go-mod/pkg"
    cache.mkdir(parents=True)
    (cache / "module.go").write_text("package pkg\n")
    (cache / "outside-link").symlink_to(outside)
    (cache / "module.go").chmod(0o444)
    for path in (cache, cache.parent):
        path.chmod(0o555)


def _outside(tmp_path: Path) -> Path:
    outside = tmp_path / "outside.txt"
    outside.write_text("unrelated bytes")
    outside.chmod(0o444)
    return outside


def _state(env: dict[str, str]) -> Path:
    state = Path(env["SLOT_STATE_DIR"]) / "slopmeister-slot1"
    state.mkdir(parents=True)
    (state / ".slot.env").write_text(IDENTITY)
    return state


def _down(env, repository, *flags):
    return _task(env, "slot:down", "--", str(repository), "slopmeister", NAME, *flags)


def test_public_down_removes_a_worktree_that_holds_a_readonly_tree(tmp_path):
    """Bug: a Go module cache left the directory on disk, or removal unlocked an outside file."""
    _, repository, env = _world(tmp_path)
    arguments = ("slot:up", "--", str(repository), "slopmeister", NAME, "--tool", "claude")
    up = _task(env, *arguments, input_text="Mode: freeform\nslot scratch\n")
    assert up.returncode == 0, up.stdout + up.stderr
    worktree, outside = repository / ".worktrees" / NAME, _outside(tmp_path)
    with (repository / ".git/info/exclude").open("a") as exclude:
        exclude.write("tmp/\n")
    _readonly_tree(worktree, outside)
    down = _down(env, repository, "--force")
    assert down.returncode == 0, down.stdout + down.stderr
    assert "slopmeister-slot1 released, data worktree" in down.stdout
    assert not worktree.exists() and not (tmp_path / "slots/slopmeister-slot1").exists()
    assert NAME not in git(repository, "worktree", "list")
    assert outside.read_text() == "unrelated bytes"
    assert stat.S_IMODE(outside.stat().st_mode) == 0o444


def test_public_down_removes_a_worktree_whose_own_directory_is_readonly(tmp_path):
    """Bug: Git left a stale link in a read-only worktree, and no rerun could finish."""
    _, repository, env = _world(tmp_path)
    arguments = ("slot:up", "--", str(repository), "slopmeister", NAME, "--tool", "claude")
    up = _task(env, *arguments, input_text="Mode: freeform\nslot scratch\n")
    assert up.returncode == 0, up.stdout + up.stderr
    worktree = repository / ".worktrees" / NAME
    worktree.chmod(0o555)
    down = _down(env, repository)
    assert down.returncode == 0, down.stdout + down.stderr
    assert not worktree.exists() and not (tmp_path / "slots/slopmeister-slot1").exists()


def test_public_down_releases_a_leftover_only_after_force(tmp_path):
    """Bug: a half-removed worktree kept its slot claimed, or was deleted unconfirmed."""
    _, repository, env = _world(tmp_path)
    leftover, state = repository / ".worktrees" / NAME, _state(env)
    _readonly_tree(leftover, _outside(tmp_path))
    refused = _down(env, repository, "--slot", "1")
    assert refused.returncode != 0 and leftover.is_dir() and state.is_dir()
    printed = re.search(r"run: (task slot:down -- .* --slot 1 --force)$", refused.stderr, re.M)
    assert printed, refused.stderr
    released = _task(env, *shlex.split(printed.group(1))[1:])
    assert released.returncode == 0, released.stdout + released.stderr
    assert not leftover.exists() and not state.exists()


def test_public_down_never_follows_a_link_at_the_worktree_path(tmp_path):
    """Bug: leftover removal deleted or unlocked a directory outside the worktree."""
    _, repository, env = _world(tmp_path)
    target, state = tmp_path / "elsewhere", _state(env)
    target.mkdir()
    (target / "kept.txt").write_text("kept bytes")
    target.chmod(0o555)
    (repository / ".worktrees").mkdir()
    (repository / ".worktrees" / NAME).symlink_to(target, target_is_directory=True)
    try:
        result = _down(env, repository, "--slot", "1", "--force")
        assert result.returncode != 0 and "is a symlink and is never followed" in result.stderr
        assert (target / "kept.txt").read_text() == "kept bytes"
        assert stat.S_IMODE(target.stat().st_mode) == 0o555
        assert state.is_dir()
    finally:
        target.chmod(0o700)


def test_forced_leftover_release_keeps_an_outside_worktree(tmp_path):
    """Bug: forced release of a leftover deleted a repository in it, with the staged content of
    its linked worktree outside."""
    _, repository, env = _world(tmp_path)
    leftover, state = repository / ".worktrees" / NAME, _state(env)
    inner, outside = leftover / "inner", tmp_path / "outside"
    git(tmp_path, "clone", "-q", str(repository), str(inner))
    git(inner, "worktree", "add", "-q", "-b", "outside", str(outside))
    (outside / "staged.txt").write_text("keep me\n")
    git(outside, "add", "staged.txt")
    result = _down(env, repository, "--slot", "1", "--force")
    assert result.returncode != 0 and "nested linked worktree" in result.stderr, result.stderr
    assert git(outside, "diff", "--cached", "--name-only").strip() == "staged.txt"
    assert state.is_dir()


def _started_slot(tmp_path):
    _, repository, env = _world(tmp_path)
    arguments = ("slot:up", "--", str(repository), "slopmeister", NAME, "--tool", "claude")
    up = _task(env, *arguments, input_text="Mode: freeform\nslot scratch\n")
    assert up.returncode == 0, up.stdout + up.stderr
    worktree = repository / ".worktrees" / NAME
    (worktree / "kept.txt").write_text("committed kept\n")
    (worktree / "gone.txt").write_text("committed gone\n")
    (worktree / "hidden.txt").write_text("committed hidden\n")
    git(worktree, "add", "kept.txt", "gone.txt", "hidden.txt")
    git(worktree, "commit", "-qm", "Track files")
    git(worktree, "update-index", "--assume-unchanged", "hidden.txt")
    return repository, worktree, env, Path(env["SLOT_STATE_DIR"]) / "slopmeister-slot1"


def test_halfway_stopped_removal_finishes_with_the_logged_command(tmp_path, monkeypatch):
    """Bug: a timed-out git worktree remove left .git without .slot.env and deleted tracked files,
    so the slot:down command named in the log refused and stranded the slot."""
    repository, worktree, env, state = _started_slot(tmp_path)
    real_run = allocation.subprocess.run

    def stop_halfway(argv, *args, **kwargs):
        if argv[:5] == ["git", "-C", str(repository), "worktree", "remove"]:
            (worktree / ".slot.env").unlink()
            (worktree / "gone.txt").unlink()
            (worktree / "hidden.txt").unlink()
            raise subprocess.TimeoutExpired(argv, kwargs.get("timeout", 90))
        return real_run(argv, *args, **kwargs)

    with monkeypatch.context() as patched:
        patched.setattr(allocation.subprocess, "run", stop_halfway)
        stopped = _down(env, repository, "--slot", "1")
    assert stopped.returncode != 0 and "timed out" in stopped.stderr
    assert (worktree / ".git").is_file() and not (worktree / ".slot.env").exists()
    assert not (worktree / "gone.txt").exists() and not (worktree / "hidden.txt").exists()
    assert (worktree / "kept.txt").is_file() and state.is_dir()
    logged = workspace_removal._slot_command(str(repository), "slopmeister", NAME, "1")
    finished = subprocess.run(
        shlex.split(logged), env=env, capture_output=True, text=True, timeout=90
    )
    assert finished.returncode == 0, finished.stdout + finished.stderr
    assert not worktree.exists() and not state.exists()
    assert NAME not in git(repository, "worktree", "list")


def test_halfway_recovery_refuses_changed_content_and_staged_work(tmp_path):
    """Bug: halfway recovery must still refuse edited content, hidden edits and staged changes."""
    repository, worktree, env, state = _started_slot(tmp_path)
    for gone in (".slot.env", "gone.txt", "hidden.txt"):
        (worktree / gone).unlink()

    (worktree / "kept.txt").write_text("edited\n")
    edited = _down(env, repository, "--slot", "1")
    assert edited.returncode != 0 and "uncommitted work" in edited.stderr
    (worktree / "kept.txt").write_text("committed kept\n")

    git(worktree, "update-index", "--assume-unchanged", "kept.txt")
    (worktree / "kept.txt").write_text("hidden edit\n")
    hidden_edit = _down(env, repository, "--slot", "1")
    assert hidden_edit.returncode != 0 and "uncommitted work" in hidden_edit.stderr
    (worktree / "kept.txt").write_text("committed kept\n")
    git(worktree, "update-index", "--no-assume-unchanged", "kept.txt")

    git(worktree, "rm", "-q", "gone.txt")
    staged = _down(env, repository, "--slot", "1")
    assert staged.returncode != 0 and "uncommitted work" in staged.stderr
    assert worktree.is_dir() and state.is_dir()


def test_halfway_recovery_refuses_missing_slot_and_mismatched_state(tmp_path):
    """Bug: halfway recovery must take identity from state only when plot, slot and name match."""
    repository, worktree, env, state = _started_slot(tmp_path)
    for gone in (".slot.env", "gone.txt", "hidden.txt"):
        (worktree / gone).unlink()

    without_slot = _down(env, repository)
    assert without_slot.returncode != 0 and "carries no .slot.env" in without_slot.stderr

    saved = (state / ".slot.env").read_text()
    for wrong in (
        saved.replace(f"SLOT_NAME={NAME}", "SLOT_NAME=other-slot"),
        saved.replace("SLOT_TARGET=slopmeister", "SLOT_TARGET=other"),
        saved.replace("SLOT=1", "SLOT=2"),
    ):
        (state / ".slot.env").write_text(wrong)
        mismatched = _down(env, repository, "--slot", "1")
        assert mismatched.returncode != 0 and worktree.is_dir() and state.is_dir()

    (state / ".slot.env").write_text(saved)
    finished = _down(env, repository, "--slot", "1")
    assert finished.returncode == 0, finished.stdout + finished.stderr
    assert not worktree.exists() and not state.exists()


def test_halfway_recovery_refuses_replacement_directory_over_tracked_file(tmp_path):
    """Bug: Git reports a tracked file replaced by a directory as ' D ', so recovery deleted it."""
    repository, worktree, env, state = _started_slot(tmp_path)
    for gone in (".slot.env", "gone.txt", "hidden.txt"):
        (worktree / gone).unlink()
    (worktree / "kept.txt").unlink()
    (worktree / "kept.txt").mkdir()
    (worktree / "kept.txt/new.txt").write_text("unsaved work\n")
    refused = _down(env, repository, "--slot", "1")
    assert refused.returncode != 0 and "uncommitted work" in refused.stderr
    assert (worktree / "kept.txt/new.txt").read_text() == "unsaved work\n"
    assert state.is_dir()


def _submodule_slot(tmp_path):
    repository, worktree, env, state = _started_slot(tmp_path)
    upstream = scratch_repo(tmp_path / "child-upstream")
    for name, body in (
        ("keep.txt", "sub keep\n"),
        ("gone.txt", "sub gone\n"),
        ("hidden.txt", "h\n"),
    ):
        (upstream / name).write_text(body)
    git(upstream, "add", "keep.txt", "gone.txt", "hidden.txt")
    git(upstream, "commit", "-qm", "Populate submodule")
    git(
        worktree, "-c", "protocol.file.allow=always", "submodule", "add", "-q", str(upstream), "sub"
    )
    git(worktree, "commit", "-qm", "Add submodule")
    sub = worktree / "sub"
    git(sub, "update-index", "--assume-unchanged", "hidden.txt")
    for gone in (
        worktree / ".slot.env",
        worktree / "gone.txt",
        sub / "gone.txt",
        sub / "hidden.txt",
    ):
        gone.unlink()
    return repository, worktree, env, state, upstream, sub


def test_halfway_recovery_handles_initialized_submodule_and_keeps_nested_guards(tmp_path):
    """Bug: missing files inside a registered submodule blocked recovery, while edits, moved
    submodule commits and independent nested repositories must still refuse."""
    repository, worktree, env, state, upstream, sub = _submodule_slot(tmp_path)

    (sub / "keep.txt").write_text("edited\n")
    edited = _down(env, repository, "--slot", "1")
    assert edited.returncode != 0 and "uncommitted work" in edited.stderr
    (sub / "keep.txt").write_text("sub keep\n")

    git(upstream, "commit", "-qm", "Upstream advance", "--allow-empty")
    git(sub, "-c", "protocol.file.allow=always", "fetch", "-q", "origin")
    recorded = git(sub, "rev-parse", "HEAD").strip()
    git(sub, "checkout", "-q", "--detach", "FETCH_HEAD")
    moved = _down(env, repository, "--slot", "1")
    assert moved.returncode != 0 and "uncommitted work" in moved.stderr
    git(sub, "checkout", "-q", "--detach", recorded)

    other = worktree / "independent"
    git(
        tmp_path,
        "clone",
        "-q",
        "--separate-git-dir",
        str(tmp_path / "ind.git"),
        str(upstream),
        str(other),
    )
    (other / "gone.txt").unlink()
    independent = _down(env, repository, "--slot", "1")
    assert independent.returncode != 0 and "uncommitted changes" in independent.stderr
    (other / "gone.txt").write_text("sub gone\n")

    finished = _down(env, repository, "--slot", "1")
    assert finished.returncode == 0, finished.stdout + finished.stderr
    assert not worktree.exists() and not state.exists()


def test_halfway_recovery_keeps_a_same_named_worktree_in_another_repository(tmp_path):
    """A session name alone cannot identify the slot's repository."""
    repository, owner, env, state = _started_slot(tmp_path)
    data = state / "keep.txt"
    data.write_text("slot data")
    other = scratch_repo(tmp_path / "other")
    worktree = other / ".worktrees" / NAME
    git(other, "worktree", "add", "-q", "-b", NAME, str(worktree))
    for flags in ([], ["--force"]):
        refused = _down(env, other, "--slot", "1", *flags)
        assert refused.returncode != 0 and "has no valid slot record" in refused.stderr
        assert worktree.is_dir() and (owner / ".slot.env").is_file()
        assert data.read_text() == "slot data"
    record = other / ".git/worktrees" / NAME / "slopmeister-config/state.json"
    record.parent.mkdir(parents=True)
    for payload, expected in (
        ({"worktree": str(worktree.resolve()), "plot": "slopmeister", "allocation": None}, "plot"),
        (
            {"worktree": str(owner.resolve()), "plot": "slopmeister", "allocation": ".slot.env"},
            "has no valid slot record",
        ),
    ):
        record.write_text(json.dumps(payload))
        record.chmod(0o600)
        refused = _down(env, other, "--slot", "1", "--force")
        assert refused.returncode != 0 and expected in refused.stderr
        assert worktree.is_dir() and (owner / ".slot.env").is_file()
        assert data.read_text() == "slot data"
    finished = _down(env, repository)
    assert finished.returncode == 0, finished.stdout + finished.stderr
    assert not owner.exists() and not state.exists() and worktree.is_dir()
