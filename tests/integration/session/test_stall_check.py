"""A Hypergrowth stall restart reads the worker's process tree, never its screen."""

import os
import signal
import subprocess
import time

import pytest

from slopmeister.session import process_tree

SPAWN_SECONDS = 10


@pytest.mark.parametrize(
    ("job", "action"),
    [("", None), ('/bin/bash -c "sleep 60; :" &', "running-command")],
    ids=["idle", "background-job"],
)
def test_a_background_job_under_an_ended_turn_blocks_the_restart(
    tmp_path, monkeypatch, job, action
):
    """Bug: a worker whose turn ended still runs a background check or review, and the restart
    stops it with the worker, because the screen and the agent census cannot show it."""
    # macOS kills renamed copies of system programs, so sh stands in for the agent and sleep
    # for its idle helper. The read uses the real process table and working directories.
    monkeypatch.setitem(process_tree.IDLE_HELPERS, "sh", frozenset({"sleep"}))
    agent = subprocess.Popen(
        ["/bin/sh", "-c", f"sleep 60 & {job} wait"], cwd=tmp_path, start_new_session=True
    )
    try:
        deadline = time.monotonic() + SPAWN_SECONDS
        expected = 2 if job else 1
        while time.monotonic() < deadline:
            table = process_tree._table()
            if sum(parent == agent.pid for parent, _ in table.values()) >= expected:
                break
            time.sleep(0.05)
        # Other sessions' short-lived shells exit between the two reads, which refuses by design.
        real = process_tree._table
        monkeypatch.setattr(
            process_tree,
            "_table",
            lambda: {pid: row for pid, row in real().items() if row[1] != "sh" or pid == agent.pid},
        )
        assert process_tree.commands("sh", str(tmp_path)) == action
    finally:
        os.killpg(agent.pid, signal.SIGTERM)
        agent.wait()


@pytest.mark.parametrize(
    "script",
    ["echo 1 1 claude; exit 1", "head -c 64 /dev/zero"],
    ids=["failed-read", "over-limit"],
)
def test_a_failed_or_oversized_read_refuses_the_restart(monkeypatch, script):
    """Bug: ps fails after a partial table, or a huge listing fills memory, and the restart
    proceeds on whatever arrived."""
    monkeypatch.setattr(process_tree, "MAX_OUTPUT_BYTES", 32)
    with pytest.raises(process_tree.ReadError):
        process_tree.capture(["/bin/sh", "-c", script])


def test_diagnostics_do_not_count_against_or_reach_the_read(monkeypatch):
    """Bug: a long error stream is buffered without a limit."""
    monkeypatch.setattr(process_tree, "MAX_OUTPUT_BYTES", 32)
    assert process_tree.capture(["/bin/sh", "-c", "head -c 4096 /dev/zero >&2; echo ok"]) == b"ok\n"
