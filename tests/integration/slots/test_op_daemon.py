"""A session's detached op daemon cannot recreate a released worktree."""

import json
import os
from pathlib import Path
import shlex
import subprocess
import sys

import pytest

from tests.support.fakes import fake_binary
from tests.support.installed_op import installed
from tests.support.slot_commands import _task, _world

DAEMON = """\
import json, os, signal, socket, stat, sys
from pathlib import Path
if os.fork():
    sys.exit(0)
signal.alarm(30)
root = Path(os.environ['TMPDIR'])
folder = root / f'com.agilebits.op.test-{os.getpid()}'
info = root.stat()
print(json.dumps({'pid': os.getpid(), 'root': str(root),
                  'mode': stat.S_IMODE(info.st_mode), 'uid': info.st_uid}), flush=True)
for line in sys.stdin:
    if line.strip() == 'stop':
        break
    folder.mkdir(mode=0o700, parents=True, exist_ok=True)
    os.chdir(folder)
    Path('s').unlink(missing_ok=True)
    with socket.socket(socket.AF_UNIX) as sock:
        sock.bind('s')
    os.chdir(Path.home())
    print(f'socket {stat.S_IMODE(folder.stat().st_mode):o}', flush=True)
print('stopped', flush=True)
"""


def _start_op(tmp_path, worktree):
    home, path = installed(tmp_path / "op")
    runtime = home / "runtime"
    runtime.mkdir(mode=0o700, exist_ok=True)
    script = tmp_path / "daemon.py"
    script.write_text(DAEMON)
    command = f"exec {shlex.quote(sys.executable)} {shlex.quote(str(script))}"
    fake_binary(tmp_path / "op/real", "op", command)
    scratch = worktree / ".slopmeister-tmp"
    scratch.mkdir(mode=0o700, exist_ok=True)
    env = dict(HOME=str(home), PATH=path, TMPDIR=str(scratch), XDG_RUNTIME_DIR=str(runtime))
    env.update(SLOPMEISTER_SECRET_BROKER="1", SLOPMEISTER_SESSION_WORKSPACE=str(worktree))
    return subprocess.Popen(
        ["op", "--version"],
        env=env,
        cwd=home,
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
    )


def _exchange(process, command):
    process.stdin.write(command + "\n")
    process.stdin.flush()
    return process.stdout.readline().strip()


@pytest.fixture
def daemon_slot(tmp_path):
    _, repository, env = _world(tmp_path)
    env["TMPDIR"] = str(tmp_path)
    up = _task(
        env,
        "slot:up",
        "--",
        str(repository),
        "slopmeister",
        "slopmeister-one",
        "--tool",
        "claude",
        input_text="Mode: freeform\ndaemon fixture\n",
    )
    assert up.returncode == 0, up.stdout + up.stderr
    worktree = repository / ".worktrees/slopmeister-one"
    process = _start_op(tmp_path, worktree)
    try:
        yield repository, env, worktree, process
    finally:
        try:
            assert _exchange(process, "stop") == "stopped"
            assert process.stdout.read() == ""
        finally:
            process.stdin.close()
            process.stdout.close()
            process.stderr.close()
            process.wait(timeout=5)


def test_op_daemon_cannot_recreate_a_released_worktree(daemon_slot):
    repository, env, worktree, process = daemon_slot
    line = process.stdout.readline()
    assert line, process.stderr.read()
    daemon = json.loads(line)
    assert process.wait(timeout=5) == 0 and daemon["pid"] != process.pid
    assert _exchange(process, "write") == "socket 700"
    down = _task(env, "slot:down", "--", str(repository), "slopmeister", "slopmeister-one")
    assert down.returncode == 0, down.stdout + down.stderr
    assert not worktree.exists()
    assert _exchange(process, "write") == "socket 700"
    outcome = (Path(daemon["root"]).is_relative_to(worktree), worktree.exists())
    print(
        f"active daemon after release: temporary root under worktree={outcome[0]}, "
        f"worktree recreated={outcome[1]}; socket mode=700"
    )
    assert outcome == (False, False)
    assert (daemon["mode"], daemon["uid"]) == (0o700, os.getuid())
