"""The lease outlives cancelled writers, including children that outlive their leader."""

import contextlib
import fcntl
import importlib.util
import os
from pathlib import Path
import pty
import select
import shlex
import signal
import subprocess
import sys
import time
from types import SimpleNamespace

import pytest

from slopmeister.vault.runtime import repository
from tests.integration.vault import subprocess_env
from tests.support.repos import GIT_ENV, scratch_repo
from tests.support.vault_lease import LOAD, LOCK, busy, command


def test_hung_transaction_has_a_named_deadline_and_keeps_dirty_state(tmp_path: Path):
    note = tmp_path / "note.md"
    argv, _ = command(tmp_path, "")
    # A shell writer starts inside the 2 s deadline even on a loaded host, unlike Python.
    writer = f"#!/bin/sh\nprintf dirty > {shlex.quote(str(note))}\nexec /bin/sleep 30\n"
    Path(argv[-1]).write_text(writer)
    argv.insert(argv.index("--"), "--command-timeout=2")
    result = subprocess.run(argv, capture_output=True, text=True, timeout=10)
    assert note.read_text() == "dirty"
    assert result.returncode == 124 and "vault transaction timed out" in result.stderr


@pytest.mark.parametrize("seconds", ["0", "-1", "nan", "inf"])
def test_invalid_execution_limit_refuses_before_writer(tmp_path: Path, seconds: str):
    marker = tmp_path / "called"
    argv, _ = command(tmp_path, f"from pathlib import Path\nPath({str(marker)!r}).touch()\n")
    boundary = argv.index("--")
    argv[boundary:boundary] = ["--command-timeout", seconds]
    result = subprocess.run(argv, capture_output=True, text=True, timeout=5)
    assert result.returncode == 2 and "positive finite" in result.stderr
    assert not marker.exists()


def wait_file(path: Path) -> str:
    deadline = time.monotonic() + 3
    while time.monotonic() < deadline:
        if path.exists() and path.read_text():
            return path.read_text()
        time.sleep(0.01)
    raise AssertionError(f"writer never reached {path.name}")


def client_process(root: Path, git: Path, writer: str) -> subprocess.Popen:
    holder = root / "holder"
    holder.write_text(
        f"#!{sys.executable}\n"
        + LOAD.replace("lease.KILL_GRACE = 0.2", "lease.KILL_GRACE = 0.6").replace(
            "lease.COMMAND_TIMEOUT = 0.2", "lease.COMMAND_TIMEOUT = 10"
        )
    )
    holder.chmod(0o755)
    env = subprocess_env()
    argv = [sys.executable, str(holder), "--git-dir", str(git), "--kind", "manual", "--", writer]
    return subprocess.Popen(
        [
            sys.executable,
            "-c",
            "import os; from slopmeister.vault.runtime.repository import _wait_holder; "
            f"raise SystemExit(_wait_holder({argv!r}, dict(os.environ)))",
        ],
        env=env,
        start_new_session=True,
        stderr=subprocess.PIPE,
        text=True,
    )


def stop_client(client: subprocess.Popen, group: int) -> None:
    with contextlib.suppress(ProcessLookupError):
        os.killpg(group, signal.SIGKILL)
    if client.poll() is None:
        os.killpg(client.pid, signal.SIGKILL)
        client.wait(timeout=3)


@pytest.mark.parametrize("sig", [signal.SIGINT, signal.SIGTERM, signal.SIGHUP])
def test_client_group_cancellation_keeps_lease_until_descendants_stop(tmp_path: Path, sig: int):
    ready, term, writes = (tmp_path / name for name in ("ready", "term", "writes"))
    body = f"""import os, signal, time
from pathlib import Path
signal.signal(signal.SIGTERM, lambda *_: Path({str(term)!r}).touch())
if os.fork() == 0:
    Path({str(ready)!r}).write_text(str(os.getpgrp()))
    while True:
        Path({str(writes)!r}).write_text(str(time.monotonic()))
        time.sleep(0.01)
time.sleep(20)
"""
    argv, git = command(tmp_path, body)
    client = client_process(tmp_path, git, argv[-1])
    group = int(wait_file(ready))
    try:
        os.killpg(client.pid, sig)
        wait_file(writes)
        time.sleep(0.1)
        assert term.exists() and busy(git), "lease released while the writer was still alive"
        client.wait(timeout=4)
        with (git / "slopmeister-coordination/commit.lock").open("r+") as competitor:
            fcntl.flock(competitor, fcntl.LOCK_EX | fcntl.LOCK_NB)
            before = writes.read_bytes()
            time.sleep(0.1)
            assert writes.read_bytes() == before, "old child wrote under the new lease"
        _, error = client.communicate(timeout=1)
        assert client.returncode == 128 + sig and "cancelled" in error
    finally:
        stop_client(client, group)


def test_child_cannot_keep_writing_after_its_leader_exits(tmp_path: Path):
    marker = tmp_path / "writes"
    argv, git = command(
        tmp_path,
        f"""import os, signal, time
from pathlib import Path
if os.fork() == 0:
    signal.signal(signal.SIGTERM, signal.SIG_IGN)
    while True:
        Path({str(marker)!r}).write_text(str(time.monotonic()))
        time.sleep(0.01)
while not Path({str(marker)!r}).exists(): time.sleep(0.01)
""",
    )
    result = subprocess.run(argv, capture_output=True, text=True, timeout=4)
    before = marker.read_bytes()
    time.sleep(0.1)
    assert marker.read_bytes() == before and not busy(git)
    assert result.returncode == 0


def test_init_timeout_reports_partial_repository_without_deleting_it(monkeypatch, tmp_path, capsys):
    vault, git = tmp_path / "vault", tmp_path / "partial.git"
    (vault / "_system").mkdir(parents=True)
    monkeypatch.setenv("VAULT_GIT_DIR", str(git))

    def partial(argv, **options):
        git.mkdir()
        (git / "partial").write_text("preserve")
        raise subprocess.TimeoutExpired(argv, options.get("timeout", 0))

    monkeypatch.setattr(subprocess, "run", partial)
    assert repository.init_cli(str(vault), None) == 124
    error = capsys.readouterr().err
    assert "git timed out" in error and str(git) in error and "move it aside" in error
    assert (git / "partial").read_text() == "preserve"


def test_terminal_transaction_has_its_own_group_and_completes_git_show(tmp_path: Path):
    repo = scratch_repo(tmp_path / "repo")
    argv, _ = command(
        tmp_path,
        f"""import os, subprocess, sys
assert sys.stdin.isatty()
assert os.getpgrp() == os.getpid()
raise SystemExit(subprocess.run(['git', '-C', {str(repo)!r}, 'show', '--stat']).returncode)
""",
    )
    master, slave = pty.openpty()
    try:
        environment = subprocess_env() | {**GIT_ENV, "GIT_PAGER": "cat"}
        result = subprocess.run(
            argv, env=environment, stdin=slave, stdout=slave, stderr=subprocess.PIPE, timeout=10
        )
        assert result.returncode == 0, result.stderr
        assert select.select([master], [], [], 1)[0], result.stderr
        assert b"Initial" in os.read(master, 4096)
    finally:
        os.close(master)
        os.close(slave)


@pytest.mark.parametrize("unavailable", [False, True])
def test_terminal_ownership_is_saved_before_the_os_removes_the_group(monkeypatch, unavailable):
    spec = importlib.util.spec_from_file_location("vault_lock", LOCK)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    reaped, restored = [], []

    def wait():
        reaped.append(True)
        return 0

    def group(_):
        if unavailable:
            raise OSError("terminal disconnected")
        return -1 if reaped else process.pid

    process = SimpleNamespace(pid=123, wait=wait)
    monkeypatch.setattr(module, "signal_group", lambda *_: None)
    monkeypatch.setattr(module.time, "sleep", lambda _: None)
    monkeypatch.setattr(module.os, "tcgetpgrp", group)
    monkeypatch.setattr(module, "foreground", lambda fd, group: restored.append((fd, group)))
    with pytest.raises(OSError) if unavailable else contextlib.nullcontext():
        assert module.finish(process, False, 7) == 0
    assert reaped
    assert restored == ([] if unavailable else [(7, os.getpgrp())])
