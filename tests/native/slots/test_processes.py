"""Slot status uses the real macOS listener inventory."""

from pathlib import Path
import subprocess
import sys

from slopmeister.slots import allocation, status

ROOT = Path(__file__).resolve().parents[3]


def _start_listener(cwd: Path) -> tuple[subprocess.Popen[str], int]:
    child = subprocess.Popen(
        [
            sys.executable,
            "-c",
            "import socket,time; s=socket.socket(); s.bind(('127.0.0.1',0)); "
            "s.listen(); print(s.getsockname()[1],flush=True); time.sleep(30)",
        ],
        cwd=cwd,
        stdout=subprocess.PIPE,
        text=True,
    )
    assert child.stdout is not None
    return child, int(child.stdout.readline())


def test_native_listener_inventory_preserves_pid_port_and_working_directory(tmp_path):
    """Bug: the Python port lost listener attribution or guessed a foreign process cwd."""
    child, port = _start_listener(tmp_path)
    try:
        listeners = allocation.bound_ports()
        assert allocation.Listener(port, child.pid, "Python") in listeners or any(
            row.port == port and row.pid == child.pid for row in listeners
        )
        assert status._working_directories([child.pid]) == {child.pid: tmp_path.resolve()}
    finally:
        child.terminate()
        child.wait(timeout=5)


def test_native_listener_cwd_scan_skips_a_process_that_ends_between_steps(tmp_path):
    """Bug: one listener exiting between bound_ports and cwd lsof failed the whole slot status."""
    live, live_port = _start_listener(tmp_path)
    ending, ending_port = _start_listener(tmp_path)
    try:
        listeners = allocation.bound_ports()
        found = {(row.port, row.pid) for row in listeners}
        assert (live_port, live.pid) in found and (ending_port, ending.pid) in found
        ending.terminate()
        ending.wait(timeout=5)
        assert status._working_directories([live.pid, ending.pid]) == {live.pid: tmp_path.resolve()}
    finally:
        for child in (live, ending):
            if child.poll() is None:
                child.terminate()
                child.wait(timeout=5)
