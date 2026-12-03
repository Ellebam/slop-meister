"""The live-process preflight matches the whole session name, never a prefix of another."""

import os
import signal
import subprocess
import uuid

import pytest

from tests.integration.launch.helpers import launch, machine, target


@pytest.mark.xdist_group("launch-processes")
def test_preflight_matches_exact_name(tmp_path):
    """A session name that prefixes a live name must not match the other worker."""
    world = machine(tmp_path)
    (tmp_path / "bin/pgrep").unlink()  # the real process table, under names no worker carries
    name = f"example-client-{uuid.uuid4().hex[:8]}-wt1"
    repo = target(tmp_path / "repo")
    live = subprocess.Popen(
        ["/bin/sh", "-c", "sleep 60; true", "fake-claude", f"remote-control={name}0"],
        start_new_session=True,
    )
    try:
        launch(world, str(repo), "example-client", name)
        refused = launch(world, str(repo), "example-client", f"{name}0", ok=False)
        assert f"a live session already carries the name {name}0" in refused.stderr
    finally:
        os.killpg(live.pid, signal.SIGKILL)
        live.wait()
