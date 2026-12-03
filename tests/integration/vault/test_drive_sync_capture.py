"""Capture failures and group shutdown retain the sync command's failure status."""

import os
import signal
import subprocess
import time

import pytest

from tests.support.drive_sync import World
from tests.support.drive_sync import world as world


@pytest.mark.parametrize(("rclone_status", "expected"), [(0, 19), (7, 7)])
def test_capture_failure_keeps_rclone_error_precedence(
    world: World, rclone_status: int, expected: int
) -> None:
    capture = world.log.parent / "bin/tee"
    capture.write_text("#!/bin/bash\ncat >/dev/null\necho 'capture failed' >&2\nexit 19\n")
    capture.chmod(0o755)
    done = world.run("vault", FAKE_EXIT=str(rclone_status), FAKE_STDERR="sync diagnostic\n")
    assert world.recorded().startswith("bisync\n")
    assert "capture failed" in done.stderr
    assert done.returncode == expected
    assert not list(world.state.glob("output.*"))


def test_group_term_preserves_rclone_exit_status(world: World) -> None:
    rclone = world.log.parent / "bin/rclone"
    rclone.write_text(
        '#!/bin/bash\nif [ "$1" = version ]; then echo "rclone v1.75.1"; exit 0; fi\n'
        "trap 'exit 7' TERM\n"
        'echo ready > "$FAKE_LOG"\nwhile :; do sleep 0.1; done\n'
    )
    with subprocess.Popen(
        [*world.command, "vault"], env=world.env, stderr=subprocess.PIPE, start_new_session=True
    ) as proc:
        try:
            deadline = time.monotonic() + 5
            while world.recorded() != "ready\n":
                assert proc.poll() is None and time.monotonic() < deadline
                time.sleep(0.01)
            os.killpg(proc.pid, signal.SIGTERM)
            _, stderr = proc.communicate(timeout=5)
            assert proc.returncode == 7, stderr
        finally:
            if proc.poll() is None:
                os.killpg(proc.pid, signal.SIGKILL)
                proc.wait(timeout=5)
    assert not list(world.state.glob("output.*"))
