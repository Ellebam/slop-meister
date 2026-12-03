"""The retained lock helper admits the installed command without weakening its guards."""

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

import pytest

from tests.integration.vault import subprocess_env
from tests.support.vault_lease import LOAD, busy, command

ROOT = Path(__file__).resolve().parents[3]
LOCK = ROOT / "plots/vault/bin/vault-lock.py"
# Force the reachable early-read race instead of depending on process scheduling.
TERMINAL_SETUP = """import os, time
foreground = lease.foreground
def handoff(fd, group, *, resume=False):
    if resume:
        deadline, event = time.monotonic() + 2, None
        while event is None and time.monotonic() < deadline:
            event = os.waitid(os.P_PID, group, os.WSTOPPED | os.WEXITED | os.WNOHANG | os.WNOWAIT)
            time.sleep(0.01)
        assert event and event.si_code == os.CLD_STOPPED, event
    foreground(fd, group, resume=resume)
lease.foreground = handoff
code = lease.main()
print('RESTORED', os.tcgetpgrp(0) == os.getpgrp(), flush=True)
raise SystemExit(code)
"""


def call(git_dir: Path, launcher: Path, *extra: str) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        [
            str(LOCK),
            "--git-dir",
            str(git_dir),
            "--kind",
            "manual",
            *extra,
            "--",
            str(launcher),
        ],
        capture_output=True,
        text=True,
    )


def test_installed_command_is_admitted(tmp_path: Path):
    _, git_dir = command(tmp_path, "pass\n")
    assert call(git_dir, tmp_path / "slopmeister-vault", "--path", "free.md").returncode == 0


def test_direct_helper_uses_the_installed_runtime_python_version(tmp_path, monkeypatch):
    _, git_dir = command(tmp_path, "pass\n")
    old_python = tmp_path / "python3"
    old_python.write_text("#!/bin/sh\necho 'old unversioned interpreter' >&2\nexit 91\n")
    old_python.chmod(0o755)
    monkeypatch.setenv("PATH", str(tmp_path) + os.pathsep + os.environ["PATH"])
    result = call(git_dir, tmp_path / "slopmeister-vault")
    assert result.returncode == 0, result.stderr


def test_symlinked_git_and_coordination_are_refused(tmp_path: Path):
    launcher = tmp_path / "slopmeister-vault"
    launcher.write_text("#!/bin/sh\nexit 0\n")
    launcher.chmod(0o755)
    real_git = tmp_path / "real.git"
    real_git.mkdir()
    linked_git = tmp_path / "linked.git"
    linked_git.symlink_to(real_git)
    assert call(linked_git, launcher).returncode != 0
    coordination = real_git / "slopmeister-coordination"
    outside = tmp_path / "outside"
    outside.mkdir()
    coordination.symlink_to(outside)
    assert call(real_git, launcher).returncode != 0


@pytest.mark.parametrize("path", [".", "./", "././", "bad\nname"])
def test_lock_refuses_root_and_control_paths_before_running_command(
    tmp_path: Path, path: str
) -> None:
    git_dir = tmp_path / "vault.git"
    git_dir.mkdir()
    marker = tmp_path / "called"
    launcher = tmp_path / "slopmeister-vault"
    launcher.write_text(f"#!/bin/sh\ntouch {marker!s}\n")
    launcher.chmod(0o755)
    assert call(git_dir, launcher, "--path", path).returncode != 0
    assert not marker.exists()


def test_job_control_ignores_a_writer_that_exited_since_the_last_poll():
    """Bug: a writer exiting between polls crashed the lease with ChildProcessError."""
    spec = importlib.util.spec_from_file_location("vault_lock", LOCK)
    lease = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(lease)
    process = subprocess.Popen(["true"])
    try:
        deadline = time.monotonic() + 5
        while not lease.exit_status(process) and time.monotonic() < deadline:
            time.sleep(0.01)
        assert lease.exit_status(process), "the writer never exited"
        lease.job_control(process)
    finally:
        process.wait(timeout=3)
    assert process.returncode == 0


def read_until(fd: int, marker: bytes) -> bytes:
    deadline, output = time.monotonic() + 5, b""
    while marker not in output and time.monotonic() < deadline:
        if select.select([fd], [], [], 0.05)[0]:
            try:
                chunk = os.read(fd, 4096)
            except OSError:
                break
            if not chunk:
                break
            output += chunk
    assert marker in output, output.decode(errors="replace")
    return output


def terminal_writer(root: Path) -> tuple[list[str], Path]:
    argv, git = command(
        root,
        """import os, signal
tty = os.open('/dev/tty', os.O_RDWR)
signal.signal(signal.SIGCONT, lambda *_: os.write(tty, b'RESUMED\\n'))
os.write(tty, b'PROMPT\\n')
answer = os.read(tty, 100)
assert os.tcgetpgrp(tty) == os.getpgrp()
assert answer == b'approved\\n'
os.write(tty, b'ACCEPTED\\n')
""",
    )
    holder = root / "holder.py"
    holder.write_text(
        LOAD.replace("lease.COMMAND_TIMEOUT = 0.2", "lease.COMMAND_TIMEOUT = 2").replace(
            "raise SystemExit(lease.main())",
            TERMINAL_SETUP,
        )
    )
    return [argv[0], str(holder), *argv[3:]], git


def terminal_process(argv: list[str]) -> tuple[subprocess.Popen, int]:
    master, slave = pty.openpty()
    setup = (
        "import fcntl, os, sys, termios; "
        "fcntl.ioctl(0, termios.TIOCSCTTY, 0); "
        "attrs = termios.tcgetattr(0); attrs[3] |= termios.TOSTOP | termios.ICANON | termios.ISIG; "
        "attrs[6][termios.VINTR] = b'\x03'; "
        "termios.tcsetattr(0, termios.TCSANOW, attrs); os.execv(sys.argv[1], sys.argv[1:])"
    )
    try:
        process = subprocess.Popen(
            [sys.executable, "-c", setup, *argv],
            start_new_session=True,
            stdin=slave,
            stdout=slave,
            stderr=slave,
            env=subprocess_env()
            | {
                "HISTFILE": os.devnull,
                "INPUTRC": os.devnull,
                "PROMPT_COMMAND": "",
                "PS1": "vault-test> ",
                "LC_ALL": "C",
            },
        )
    finally:
        os.close(slave)
    return process, master


@pytest.mark.parametrize("action,expected", [(b"approved\n", 0), (b"\x03", 130), (b"", 124)])
def test_controlling_terminal_prompts_cancel_and_restore(tmp_path, action, expected):
    argv, git = terminal_writer(tmp_path)
    process, fd = terminal_process(argv)
    try:
        read_until(fd, b"PROMPT")
        assert busy(git), "writer started outside the lease"
        if action:
            os.write(fd, action)
        output = read_until(fd, b"RESTORED True")
        assert process.wait(timeout=3) == expected, output
        assert not busy(git)
        if expected == 0:
            assert b"ACCEPTED" in output
        if expected == 130:
            assert b"vault transaction cancelled" in output
        if expected == 124:
            assert b"vault transaction timed out" in output
    finally:
        os.close(fd)
        if process.poll() is None:
            os.killpg(process.pid, signal.SIGKILL)
            process.wait(timeout=3)


def test_ctrl_z_returns_to_the_shell_and_fg_resumes_the_writer(tmp_path):
    argv, git = terminal_writer(tmp_path)
    shell, fd = terminal_process(["/bin/bash", "--noprofile", "--norc", "-i"])
    try:
        read_until(fd, b"vault-test> ")
        os.write(fd, shlex.join(argv).encode() + b"\n")
        read_until(fd, b"PROMPT")
        os.write(fd, b"\x1a")
        read_until(fd, b"Stopped")
        assert busy(git), "a suspended writer lost its lease"
        os.write(fd, b"fg\n")
        read_until(fd, b"RESUMED")
        os.write(fd, b"approved\n")
        output = read_until(fd, b"vault-test> ")
        assert b"RESTORED True" in output and b"ACCEPTED" in output and not busy(git)
        os.write(fd, b"exit\n")
        read_until(fd, b"exit\r\nexit\r\n")
        assert shell.wait(timeout=3) == 0
    finally:
        os.close(fd)
        if shell.poll() is None:
            os.killpg(shell.pid, signal.SIGKILL)
            shell.wait(timeout=3)
