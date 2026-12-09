"""The lease outlives cancelled writers, including children that outlive their leader."""

from collections.abc import Callable
import contextlib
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
    # Only an upper bound: a loaded two-CPU runner can take seconds to start Python.
    deadline = time.monotonic() + 10
    while time.monotonic() < deadline:
        if path.exists() and path.read_text():
            return path.read_text()
        time.sleep(0.01)
    raise AssertionError(f"writer never reached {path.name}")


def client_process(root: Path, git: Path, writer: str, hold: Path, kills: Path) -> subprocess.Popen:
    holder = root / "holder"
    # While the hold file exists, SIGKILL is withheld, like a member still inside a system call.
    withheld = f"""import os, signal
_signal_group = lease.signal_group
def signal_group(pid, signum):
    if signum == signal.SIGKILL and os.path.exists({str(hold)!r}):
        with open({str(kills)!r}, "a") as log:
            log.write("kill\\n")
        return
    _signal_group(pid, signum)
lease.signal_group = signal_group
"""
    holder.write_text(
        f"#!{sys.executable}\n"
        + LOAD.replace("lease.KILL_GRACE = 0.2", "lease.KILL_GRACE = 0.6")
        .replace("lease.COMMAND_TIMEOUT = 0.2", "lease.COMMAND_TIMEOUT = 10")
        .replace("raise SystemExit", withheld + "raise SystemExit")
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


def running(pid: int) -> bool:
    state = subprocess.run(
        ["ps", "-o", "stat=", "-p", str(pid)], capture_output=True, text=True, timeout=5
    ).stdout.strip()
    return bool(state) and not state.startswith("Z")


def wait_until(done: Callable[[], bool], timeout: float = 10) -> None:
    # Only an upper bound, the caller's assertion decides.
    deadline = time.monotonic() + timeout
    while not done() and time.monotonic() < deadline:
        time.sleep(0.01)


def withheld_kills(kills: Path) -> int:
    return len(kills.read_text().splitlines()) if kills.exists() else 0


@pytest.mark.parametrize("sig", [signal.SIGINT, signal.SIGTERM, signal.SIGHUP])
def test_client_group_cancellation_keeps_lease_until_descendants_stop(tmp_path: Path, sig: int):
    ready, hold, kills = (tmp_path / name for name in ("ready", "hold", "kills"))
    body = f"""import os, signal, time
from pathlib import Path
signal.signal(signal.SIGTERM, lambda *_: os._exit(0))
if os.fork() == 0:
    signal.signal(signal.SIGTERM, signal.SIG_IGN)
    Path({str(ready)!r}).write_text(f"{{os.getpid()}} {{os.getpgrp()}}")
    while True:
        time.sleep(0.01)
time.sleep(20)
"""
    argv, git = command(tmp_path, body)
    hold.touch()
    client = client_process(tmp_path, git, argv[-1], hold, kills)
    child, group = map(int, wait_file(ready).split())
    try:
        os.killpg(client.pid, sig)
        # The first withheld kill is the holder's group kill. A second one only comes from a
        # holder that still waits for the child, while an early release frees the lease.
        wait_until(lambda: withheld_kills(kills) >= 2 or not busy(git))
        assert running(child) and busy(git), "lease released while the writer's child was alive"
        # Keep the child past the 0.6 s kill grace so the holder warns once, still holding.
        wait_until(lambda: withheld_kills(kills) >= 20 or not busy(git))
        assert running(child) and busy(git), "lease released after the kill-grace warning"
        hold.unlink()
        client.wait(timeout=10)
        assert not running(child) and not busy(git)
        _, error = client.communicate(timeout=1)
        assert client.returncode == 128 + sig and "cancelled" in error
        # A slow leader can still be exiting when the warning names the live members, and a
        # timed-out scan names none.
        warned = f"vault process group {group} still running after kill: "
        live = [
            line.split(warned, 1)[1].split(";")[0].split()
            for line in error.splitlines()
            if warned in line
        ]
        assert len(live) == 1 and (str(child) in live[0] or live[0][0] == "unknown")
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


def load_lease():
    spec = importlib.util.spec_from_file_location("vault_lock", LOCK)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def test_a_zombie_leader_with_running_threads_counts_as_live(tmp_path: Path, monkeypatch):
    # Linux shows a killed process as "Zl" while another of its threads finishes a call.
    ps = tmp_path / "ps"
    ps.write_text("#!/bin/sh\nprintf '11 5 Zl\\n12 5 Z+\\n13 5 S\\n14 6 R\\n'\n")
    ps.chmod(0o755)
    monkeypatch.setenv("PATH", f"{tmp_path}{os.pathsep}{os.environ['PATH']}")
    assert load_lease().live_members(5) == ["11", "13"]


def test_a_failed_warning_write_keeps_waiting_for_the_group(monkeypatch):
    module = load_lease()
    scans = iter([["7"], ["7"], []])
    monkeypatch.setattr(module, "live_members", lambda _: next(scans))
    monkeypatch.setattr(module, "signal_group", lambda *_: None)
    monkeypatch.setattr(module, "KILL_GRACE", 0)
    monkeypatch.setattr(module.time, "sleep", lambda _: None)
    read, write = os.pipe()
    os.close(read)
    # The suppression covers the failed flush on close. A drain stopped by the write leaves scans.
    with contextlib.suppress(OSError), open(write, "w") as stderr:
        monkeypatch.setattr(sys, "stderr", stderr)
        module.drain(7)
    assert next(scans, None) is None


@pytest.mark.parametrize("unavailable", [False, True])
def test_terminal_ownership_is_saved_before_the_os_removes_the_group(monkeypatch, unavailable):
    module = load_lease()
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
    monkeypatch.setattr(module, "live_members", lambda _: [])
    monkeypatch.setattr(module.time, "sleep", lambda _: None)
    monkeypatch.setattr(module.os, "tcgetpgrp", group)
    monkeypatch.setattr(module, "foreground", lambda fd, group: restored.append((fd, group)))
    with pytest.raises(OSError) if unavailable else contextlib.nullcontext():
        assert module.finish(process, False, 7) == 0
    assert reaped
    assert restored == ([] if unavailable else [(7, os.getpgrp())])
