"""A failed slot:up can be retried, and slot:down keeps a claimed worktree."""

import json
from pathlib import Path

import pytest

from tests.integration.launch.helpers import executable
from tests.support.repos import git, scratch_repo
from tests.support.slot_commands import _compose_world, _task, _world


def test_failed_compose_releases_the_name_for_a_retry(tmp_path):
    """Bug: a failed slot:up kept its branch, so the same command and name were refused."""
    _, repository, env, log = _compose_world(tmp_path)
    working = (tmp_path / "bin/docker").read_text()
    broken = working.replace(
        "    manifest=\n",
        '    case " $* " in\n'
        f"      *' logs '*) [ -f '{tmp_path / 'container'}' ] || exit 92; "
        "printf 'fixture-api | startup marker\\377\\n'; exit 0 ;;\n"
        f"      *) touch '{tmp_path / 'container'}'; echo 'startup fault' >&2; exit 1 ;;\n"
        "    esac\n    manifest=\n",
    )
    arguments = ("slot:up", "--", str(repository), "slopmeister", "slopmeister-one")
    executable(tmp_path / "bin/docker", broken)
    failed = _task(env, *arguments, input_text="Mode: freeform\ncompose fixture\n")
    assert failed.returncode != 0 and "releasing slopmeister-slot1" in failed.stderr
    assert not (repository / ".worktrees/slopmeister-one").exists()
    evidence = next(Path(env["SLOT_STATE_DIR"]).glob("slopmeister-one.failed-*/compose.log"))
    assert evidence.read_bytes() == b"fixture-api | startup marker\xff\n"
    assert str(evidence) in failed.stderr and "startup marker" not in failed.stderr
    calls = log.read_text()
    assert calls.index(" logs ") < calls.index("rm -f -v c1")
    executable(tmp_path / "bin/docker", working)
    retried = _task(env, *arguments, input_text="Mode: freeform\ncompose fixture\n")
    assert retried.returncode == 0, retried.stdout + retried.stderr
    assert (repository / ".worktrees/slopmeister-one/.slot.env").is_file()


def test_public_compose_can_start_the_same_slot_immediately_after_release(tmp_path):
    _, repository, env, _ = _compose_world(tmp_path)
    arguments = ("--", str(repository), "slopmeister")
    for name in ("slopmeister-one", "slopmeister-two"):
        started = _task(
            env,
            "slot:up",
            *arguments,
            name,
            "--slot",
            "1",
            input_text="Mode: freeform\nreuse fixture\n",
        )
        assert started.returncode == 0, started.stdout + started.stderr
        allocation = repository / ".worktrees" / name / ".slot.env"
        assert "SLOT=1\n" in allocation.read_text()
        assert f"SLOT_NAME={name}\n" in allocation.read_text()
        released = _task(env, "slot:down", *arguments, name, "--slot", "1")
        assert released.returncode == 0, released.stdout + released.stderr
        assert not allocation.parent.exists()


def test_public_down_keeps_a_worktree_whose_claim_is_active(tmp_path):
    """Bug: slot:down removed a claimed worktree and orphaned agent:claimed on its issue."""
    _, repository, env = _world(tmp_path)
    arguments = ("--", str(repository), "slopmeister", "slopmeister-one")
    up = _task(env, "slot:up", *arguments, input_text="Mode: freeform\nslot fixture\n")
    assert up.returncode == 0, up.stdout + up.stderr
    worktree = repository / ".worktrees/slopmeister-one"
    receipt = repository / ".git/worktrees/slopmeister-one/slopmeister-config/issue.json"
    for phase in ("claimed", "closing"):
        receipt.write_text(json.dumps({"issue": 7, "phase": phase}))
        down = _task(env, "slot:down", *arguments)
        assert down.returncode != 0 and "claims release" in down.stderr, down.stdout + down.stderr
        assert worktree.is_dir()
    receipt.write_text(json.dumps({"issue": 7, "phase": "closed"}))
    down = _task(env, "slot:down", *arguments)
    assert down.returncode == 0, down.stdout + down.stderr
    assert not worktree.exists()


def test_public_down_ignores_leftovers_and_refuses_tracked_changes(tmp_path):
    """Bug: leftovers in a finished slot block release, or a tracked fix disappears with it."""
    _, repository, env = _world(tmp_path)
    arguments = ("--", str(repository), "slopmeister", "slopmeister-one")
    up = _task(env, "slot:up", *arguments, input_text="Mode: freeform\nslot fixture\n")
    assert up.returncode == 0, up.stdout + up.stderr
    worktree = repository / ".worktrees/slopmeister-one"
    (worktree / "unshipped.txt").write_text("anything")
    (worktree / "tracked.txt").write_text("committed\n")
    git(worktree, "add", "tracked.txt")
    git(worktree, "commit", "-qm", "Track a file")
    (worktree / "tracked.txt").write_text("changed\n")
    refused = _task(env, "slot:down", *arguments)
    assert refused.returncode != 0 and "uncommitted work" in refused.stderr
    assert worktree.is_dir()
    git(worktree, "checkout", "--", "tracked.txt")
    # Bug: an index flag hides the tracked fix from Git status, so teardown deletes it unasked.
    git(worktree, "update-index", "--assume-unchanged", "tracked.txt")
    (worktree / "tracked.txt").write_text("changed\n")
    hidden = _task(env, "slot:down", *arguments)
    assert hidden.returncode != 0 and "uncommitted work" in hidden.stderr
    assert worktree.is_dir()
    (worktree / "tracked.txt").write_text("committed\n")
    released = _task(env, "slot:down", *arguments)
    assert released.returncode == 0, released.stdout + released.stderr
    assert not worktree.exists()


def test_public_down_refuses_a_nested_repository_owning_an_outside_worktree(tmp_path):
    """Bug: slot release deletes a nested repository whose linked worktree lives elsewhere."""
    _, repository, env = _world(tmp_path)
    arguments = ("--", str(repository), "slopmeister", "slopmeister-one")
    up = _task(env, "slot:up", *arguments, input_text="Mode: freeform\nslot fixture\n")
    assert up.returncode == 0, up.stdout + up.stderr
    worktree = repository / ".worktrees/slopmeister-one"
    nested = scratch_repo(worktree / "ignored-nested")
    git(nested, "worktree", "add", "-q", "-b", "outside", str(tmp_path / "outside"))
    refused = _task(env, "slot:down", *arguments)
    assert refused.returncode != 0 and "nested linked worktree" in refused.stderr
    assert nested.is_dir() and (tmp_path / "outside").is_dir()


@pytest.mark.parametrize("case", ["missing link", "detached commit"])
def test_public_down_refuses_a_slot_whose_work_git_cannot_see(tmp_path, case):
    """Bug: a slot without its Git link showed the main checkout's clean status, and a commit on
    a detached HEAD is on no branch, so teardown deleted the work without --force."""
    _, repository, env = _world(tmp_path)
    arguments = ("--", str(repository), "slopmeister", "slopmeister-one")
    up = _task(env, "slot:up", *arguments, input_text="Mode: freeform\nslot fixture\n")
    assert up.returncode == 0, up.stdout + up.stderr
    worktree = repository / ".worktrees/slopmeister-one"
    (worktree / "tracked.txt").write_text("committed\n")
    git(worktree, "add", "tracked.txt")
    git(worktree, "commit", "-qm", "Track a file")
    if case == "missing link":
        (worktree / ".git").unlink()
        (worktree / "tracked.txt").write_text("changed\n")
        expected = "no valid Git link"
    else:
        git(worktree, "checkout", "-q", "--detach")
        git(worktree, "commit", "-q", "--allow-empty", "-m", "Detached work")
        expected = "detached HEAD"
    refused = _task(env, "slot:down", *arguments)
    assert refused.returncode != 0 and expected in refused.stderr, refused.stderr
    assert (worktree / "tracked.txt").is_file()
