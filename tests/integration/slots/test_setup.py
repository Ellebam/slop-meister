"""Repository setup runs before delivery."""

import json
import os
from pathlib import Path
import sys

import pytest

from slopmeister.check import ownership
from slopmeister.errors import SlopmeisterError
from slopmeister.slots import allocation, setup
from tests.integration.launch.helpers import executable
from tests.support.repos import git
from tests.support.slot_commands import _compose_world, _task, _world


def configured(tmp_path, *, compose=False, failure=False):
    if compose:
        world, repository, env, _ = _compose_world(tmp_path)
    else:
        world, repository, env = _world(tmp_path)
    script = (
        "import os\nfrom pathlib import Path\n"
        "lines = Path('.slot.env').read_text().splitlines()\n"
        "allocation = dict(line.split('=', 1) for line in lines)\n"
        "assert allocation['SLOT'] == os.environ['SLOT'] == '1'\n"
        "Path('.env.local').write_text('BACKEND_PORT=' + allocation['WEB'] + '\\n')\n"
        "Path('.hooks/generated').mkdir(parents=True)\n"
        "Path('.hooks/generated/hook').write_text('generated hook\\n')\n"
        + ("raise SystemExit(17)\n" if failure else "")
    )
    (repository / "prepare.py").write_text(script)
    (repository / ".gitignore").write_text(".env.local\n.hooks/generated/\nprivate.txt\n")
    git(repository, "add", "prepare.py", ".gitignore")
    git(repository, "commit", "-qm", "Add repository setup")
    plot = world.root / "plots/slopmeister/plot.toml"
    plot.write_text(
        plot.read_text().replace(
            "max = 2\n",
            'max = 2\nsetup = ["python3", "prepare.py"]\n',
        )
    )
    return repository, env


def launch(repository, env):
    return _task(
        env,
        "slot:up",
        "--",
        str(repository),
        "slopmeister",
        "slopmeister-one",
        "--tool",
        "claude",
        input_text="Mode: freeform\nsetup fixture\n",
    )


def release(repository, env):
    # This fixture launches no worker, so do not census unrelated host sessions.
    executable(Path(env["HOME"]).parent / "bin/ps", "#!/bin/sh\nexit 0\n")
    return _task(env, "slot:down", "--", str(repository), "slopmeister", "slopmeister-one")


def test_failed_setup_rolls_back_generated_files_claim_and_stack(tmp_path):
    repository, env = configured(tmp_path, compose=True, failure=True)
    result = launch(repository, env)
    assert result.returncode != 0 and "setup exited 17" in result.stderr, (
        result.stdout + result.stderr
    )
    assert not (repository / ".worktrees/slopmeister-one").exists()
    assert not (Path(env["SLOT_STATE_DIR"]) / "slopmeister-slot1").exists()
    assert not (tmp_path / "container").exists()
    assert not (tmp_path / "network").exists()


@pytest.mark.parametrize("timeout", [False, True])
def test_setup_stops_its_children_on_exit_and_timeout(tmp_path, monkeypatch, timeout):
    data = tmp_path / "state"
    data.mkdir()
    claim = allocation.Claim(allocation.Live("scratch", 1, "scratch-one", tmp_path), data, None, {})
    child = tmp_path / "child.json"
    program = (
        "import json, os, subprocess, sys, time; from pathlib import Path; "
        "p = subprocess.Popen([sys.executable, '-c', 'import time; time.sleep(60)']); "
        "Path('child.json').write_text(json.dumps({'pid': p.pid, 'group': os.getpgrp()})); "
        + ("time.sleep(60)" if timeout else "sys.exit(0)")
    )
    monkeypatch.setattr(setup, "TIMEOUT", 2)
    if timeout:
        with pytest.raises(SlopmeisterError, match="setup exceeded 2 seconds"):
            setup._execute(claim, [sys.executable, "-c", program])
    else:
        setup._execute(claim, [sys.executable, "-c", program])
    recorded = json.loads(child.read_text())
    assert recorded["group"] != os.getpgrp()
    assert ownership.identity(recorded["pid"]) is None


def application_slot(tmp_path, *, failure=False, compose=False):
    repository, env = configured(tmp_path, compose=compose)
    script = repository / "prepare.py"
    stopped = tmp_path / "application-stopped"
    stop = (
        "import os\nfrom pathlib import Path\n"
        "data = Path(os.environ['SLOT_DATA'])\n"
        "if os.environ.get('SLOPMEISTER_SLOT_PHASE') == 'stop':\n"
        "    assert Path('.slot.env').is_file()\n"
        + (
            "    raise SystemExit(17)\n"
            if failure
            else "    (data / 'applications/fixture.json').unlink()\n"
            f"    Path({str(stopped)!r}).write_text('stopped')\n"
            "    print('SLOPMEISTER_SLOT_PHASE_OK=stop')\n"
            "    raise SystemExit(0)\n"
        )
    )
    script.write_text(
        stop + script.read_text() + "\n(data / 'applications').mkdir()\n"
        "(data / 'applications/fixture.json').write_text('owned application')\n"
    )
    git(repository, "add", "prepare.py")
    git(repository, "commit", "-qm", "Register fixture applications")
    return repository, env, stopped


def test_release_stops_registered_applications_before_removing_their_state(tmp_path):
    repository, env, stopped = application_slot(tmp_path)
    result = launch(repository, env)
    assert result.returncode == 0, result.stdout + result.stderr
    result = release(repository, env)
    assert result.returncode == 0, result.stdout + result.stderr
    assert stopped.read_text() == "stopped"
    assert not (Path(env["SLOT_STATE_DIR"]) / "slopmeister-slot1").exists()
    assert not (repository / ".worktrees/slopmeister-one").exists()


@pytest.mark.parametrize("compose", [False, True])
def test_failed_application_stop_keeps_worker_data_and_stack(tmp_path, compose):
    repository, env, stopped = application_slot(tmp_path, failure=True, compose=compose)
    result = launch(repository, env)
    assert result.returncode == 0, result.stdout + result.stderr
    result = release(repository, env)
    assert result.returncode != 0 and "setup exited 17" in result.stderr
    assert not stopped.exists()
    data = Path(env["SLOT_STATE_DIR"]) / "slopmeister-slot1"
    assert (data / ".slot.env").is_file() and (data / "applications/fixture.json").is_file()
    assert (repository / ".worktrees/slopmeister-one/.slot.env").is_file()
    if compose:
        assert (tmp_path / "container").exists() and (tmp_path / "network").exists()


def test_release_preserves_a_symlinked_application_registry(tmp_path):
    repository, env, stopped = application_slot(tmp_path)
    result = launch(repository, env)
    assert result.returncode == 0, result.stdout + result.stderr
    data = Path(env["SLOT_STATE_DIR"]) / "slopmeister-slot1"
    registry = data / "applications"
    (registry / "fixture.json").unlink()
    registry.rmdir()
    outside = tmp_path / "foreign-applications"
    outside.mkdir()
    (outside / "fixture.json").write_text("foreign process receipt")
    registry.symlink_to(outside, target_is_directory=True)
    result = release(repository, env)
    assert result.returncode != 0 and "application registry is a symlink" in result.stderr
    assert (outside / "fixture.json").read_text() == "foreign process receipt"
    assert (data / ".slot.env").is_file() and not stopped.exists()
