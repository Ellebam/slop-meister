"""Public Task slot commands allocate, inspect and release one disposable repository."""

import os
from pathlib import Path
import shlex
import shutil
import subprocess

from tests.integration.launch.helpers import executable
from tests.support.slot_commands import _compose_world, _task, _world


def _assert_allocated(repository, env):
    worktree = repository / ".worktrees/slopmeister-one"
    allocation = worktree / ".slot.env"
    assert allocation.is_file() and "SLOT=1\n" in allocation.read_text()
    status = _task(env, "slot:status", "--", str(repository))
    assert status.returncode == 0 and "slopmeister-one slot 1 slopmeister" in status.stdout
    return worktree


def _assert_released(repository, tmp_path, worktree):
    assert not worktree.exists() and not (tmp_path / "slots/slopmeister-slot1").exists()
    result = subprocess.run(
        [
            "git",
            "-C",
            str(repository),
            "show-ref",
            "--verify",
            "refs/heads/slopmeister-one",
        ]
    )
    assert result.returncode == 0


def test_public_up_status_down_round_trip_is_deterministic(tmp_path):
    """Bug: the Python port changed allocation, handoff, status or teardown user behavior."""
    _, repository, env = _world(tmp_path)
    kickoff = "Mode: freeform\nslot fixture\n"
    up = _task(
        env,
        "slot:up",
        "--",
        str(repository),
        "slopmeister",
        "slopmeister-one",
        "--tool",
        "claude",
        input_text=kickoff,
    )
    assert up.returncode == 0, up.stdout + up.stderr
    worktree = _assert_allocated(repository, env)
    checks = Path(env["XDG_STATE_HOME"]) / "slopmeister/checks"
    for name, owner in (("own", worktree.resolve()), ("other", repository)):
        (checks / f"run-{name}").mkdir(parents=True)
        (checks / f"run-{name}/finished").write_text(str(owner))
    down = _task(env, "slot:down", "--", str(repository), "slopmeister", "slopmeister-one")
    assert down.returncode == 0, down.stdout + down.stderr
    _assert_released(repository, tmp_path, worktree)
    assert [run.name for run in checks.iterdir()] == ["run-other"]


def test_public_compose_starts_from_prepared_worktree_and_reports_resources(tmp_path):
    """Bug: repository-owned Compose ran before preparation and status hid its live resources."""
    _, repository, env, log = _compose_world(tmp_path)
    up = _task(
        env,
        "slot:up",
        "--",
        str(repository),
        "slopmeister",
        "slopmeister-one",
        "--tool",
        "claude",
        input_text="Mode: freeform\ncompose fixture\n",
    )
    assert up.returncode == 0, up.stdout + up.stderr
    worktree = repository / ".worktrees/slopmeister-one"
    assert f"-f {worktree / 'docker/compose.yml'}" in log.read_text()
    status = _task(env, "slot:status", "--", str(repository))
    assert "slopmeister-one container fixture-api Up 1 second" in status.stdout
    assert "slopmeister-one network fixture-default" in status.stdout
    down = _task(env, "slot:down", "--", str(repository), "slopmeister", "slopmeister-one")
    assert down.returncode == 0, down.stdout + down.stderr
    assert "rm -f -v c1" in log.read_text() and "network rm n1" in log.read_text()
    _assert_released(repository, tmp_path, worktree)


def test_public_up_refuses_an_existing_compose_project_before_allocation(tmp_path):
    """Bug: slot:up silently adopted stale exact-label Docker resources."""
    _, repository, env, log = _compose_world(tmp_path)
    (tmp_path / "container").touch()
    result = _task(
        env,
        "slot:up",
        "--",
        str(repository),
        "slopmeister",
        "slopmeister-one",
        input_text="Mode: freeform\ncompose fixture\n",
    )
    assert result.returncode != 0
    assert "fixture-api occupies slopmeister-slot1" in result.stderr
    assert not (repository / ".worktrees/slopmeister-one").exists()
    assert not (tmp_path / "slots/slopmeister-slot1").exists()
    assert all(not line.startswith("compose ") for line in log.read_text().splitlines())


def test_public_down_refuses_a_worker_edited_slot_number(tmp_path):
    """Bug: an edited worktree SLOT redirected teardown to another allocation."""
    _, repository, env = _world(tmp_path)
    up = _task(
        env,
        "slot:up",
        "--",
        str(repository),
        "slopmeister",
        "slopmeister-one",
        input_text="Mode: freeform\nslot fixture\n",
    )
    assert up.returncode == 0, up.stdout + up.stderr
    worktree = repository / ".worktrees/slopmeister-one"
    path = worktree / ".slot.env"
    path.write_text(path.read_text().replace("SLOT=1\n", "SLOT=2\n"))
    down = _task(env, "slot:down", "--", str(repository), "slopmeister", "slopmeister-one")
    assert down.returncode != 0 and "owned state slot 1" in down.stderr
    assert worktree.is_dir() and (tmp_path / "slots/slopmeister-slot1").is_dir()
    path.write_text((tmp_path / "slots/slopmeister-slot1/.slot.env").read_text())
    released = _task(env, "slot:down", "--", str(repository), "slopmeister", "slopmeister-one")
    assert released.returncode == 0
    assert not worktree.exists() and not (tmp_path / "slots/slopmeister-slot1").exists()


def test_public_down_is_retry_safe_by_explicit_slot_number(tmp_path):
    """Bug: a repeated cleanup guessed the removed allocation or failed after success."""
    _, repository, env = _world(tmp_path)
    result = _task(
        env,
        "slot:down",
        "--",
        str(repository),
        "slopmeister",
        "slopmeister-missing",
        "--slot",
        "1",
    )
    assert result.returncode == 0 and "nothing live for slopmeister-slot1" in result.stdout


def test_portable_slot_release_does_not_depend_on_an_unreadable_host_worker(tmp_path, monkeypatch):
    """Portable slot guards must reach their own state while native clients run elsewhere."""
    host = tmp_path / "host-bin"
    marker = tmp_path / "host-census"
    ps, lsof = shutil.which("ps"), shutil.which("lsof")
    executable(
        host / "ps",
        '#!/bin/sh\nif [ "$*" = "-axo pid=,tty=,comm=" ]; then\n'
        f'touch {shlex.quote(str(marker))}\nprintf "{os.getpid()} ? codex\\n"\nexit 0\nfi\n'
        f'exec {shlex.quote(ps)} "$@"\n',
    )
    executable(
        host / "lsof",
        f'#!/bin/sh\n[ "$*" = "-a -p {os.getpid()} -d cwd -Fn" ] && exit 1\n'
        f'exec {shlex.quote(lsof)} "$@"\n',
    )
    monkeypatch.setenv("PATH", str(host) + os.pathsep + os.environ["PATH"])
    _, repo, env = _world(tmp_path)
    arguments = ("--", str(repo), "slopmeister", "slopmeister-one")
    up = _task(env, "slot:up", *arguments, input_text="Mode: freeform\nslot fixture\n")
    assert up.returncode == 0, up.stdout + up.stderr
    released = _task(env, "slot:down", *arguments)
    assert released.returncode == 0, released.stdout + released.stderr
    assert not marker.exists() and not (repo / ".worktrees/slopmeister-one").exists()
