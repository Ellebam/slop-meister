"""Integration tests for Codex app-server RPC framing, deadlines, and process-group cleanup."""

from __future__ import annotations

import os
import subprocess
import time

import pytest

from slopmeister.session import codex_plugin_rpc


def test_read_rpc_replies_handles_combined_and_partial_lines():
    """Caller: RPC reader receiving two JSON lines in one write or an incomplete line.
    Consequence: combined replies return immediately; partial replies time out at the deadline."""
    combined = subprocess.Popen(
        ["sh", "-c", 'printf \'{"id":1,"result":{}}\\n{"id":2,"result":{"ok":true}}\\n\''],
        stdout=subprocess.PIPE,
        stdin=subprocess.PIPE,
        bufsize=0,
        start_new_session=True,
    )
    try:
        replies = codex_plugin_rpc.read_rpc_replies(combined, {2}, time.monotonic() + 2.0)
        assert replies[2]["result"] == {"ok": True}
    finally:
        codex_plugin_rpc.stop_group(combined)

    partial = subprocess.Popen(
        ["sh", "-c", "printf '{\"id\":2'; sleep 5"],
        stdout=subprocess.PIPE,
        stdin=subprocess.PIPE,
        bufsize=0,
        start_new_session=True,
    )
    started = time.monotonic()
    try:
        with pytest.raises(TimeoutError):
            codex_plugin_rpc.read_rpc_replies(partial, {2}, started + 0.25)
        assert time.monotonic() - started < 0.7
    finally:
        codex_plugin_rpc.stop_group(partial)


def test_stop_group_kills_lingering_helper_after_leader_exits(tmp_path):
    """Caller: stop_group when the group leader exits immediately on SIGTERM but a child lingers.
    Consequence: escalates to SIGKILL for the remaining process group so no helper survives."""
    pid_file = tmp_path / "helper.pid"
    leader = subprocess.Popen(
        ["sh", "-c", f'(trap "" TERM; sleep 30) & echo $! > "{pid_file}"; sleep 30'],
        stdout=subprocess.PIPE,
        stdin=subprocess.PIPE,
        bufsize=0,
        start_new_session=True,
    )
    deadline = time.monotonic() + 2.0
    while not pid_file.exists() and time.monotonic() < deadline:
        time.sleep(0.02)
    helper_pid = int(pid_file.read_text().strip())
    codex_plugin_rpc.stop_group(leader)
    with pytest.raises(ProcessLookupError):
        os.kill(helper_pid, 0)


def test_spawn_app_server_discards_large_stderr_without_blocking(tmp_path):
    """Caller: spawn_app_server when Codex writes more than a pipe buffer to stderr.
    Consequence: stderr goes to DEVNULL so replies return immediately without hanging."""
    binary = tmp_path / "noisy-codex"
    binary.write_text(
        "#!/bin/sh\n"
        "dd if=/dev/zero bs=4096 count=64 2>/dev/null | tr '\\0' 'x' >&2\n"
        'printf \'{"id":2,"result":{"ok":true}}\\n\'\n'
    )
    binary.chmod(0o755)
    dirs = tuple(tmp_path / name for name in ("tmp", "ws", "sq", "lg"))
    for folder in dirs:
        folder.mkdir()
    proc = codex_plugin_rpc.spawn_app_server(binary, tmp_path, tmp_path, dirs)
    try:
        assert proc.stderr is None
        replies = codex_plugin_rpc.read_rpc_replies(proc, {2}, time.monotonic() + 5.0)
        assert replies[2]["result"] == {"ok": True}
    finally:
        codex_plugin_rpc.stop_group(proc)
