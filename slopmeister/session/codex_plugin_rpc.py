"""Isolated `codex app-server` process launch, bounded RPC reading, and process-group cleanup."""

from __future__ import annotations

import contextlib
import json
import os
from pathlib import Path
import select
import signal
import subprocess
import tempfile
import time
from typing import Any


def _group_alive(pgid: int) -> bool:
    try:
        os.killpg(pgid, 0)
        return True
    except ProcessLookupError, PermissionError:
        return False


def _wait_group_exit(process: subprocess.Popen[Any], pgid: int, seconds: float) -> bool:
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        process.poll()
        if not _group_alive(pgid):
            return True
        time.sleep(0.02)
    return not _group_alive(pgid)


def stop_group(process: subprocess.Popen[Any]) -> None:
    """Terminate the entire app-server process group, escalating to SIGKILL if helpers linger."""
    pgid = process.pid
    for sig in (signal.SIGTERM, signal.SIGKILL):
        try:
            os.killpg(pgid, sig)
        except ProcessLookupError, PermissionError:
            break
        if _wait_group_exit(process, pgid, 2.0):
            break
    with contextlib.suppress(subprocess.TimeoutExpired):
        process.wait(timeout=1.0)
    for stream in (process.stdin, process.stdout, process.stderr):
        if stream is not None:
            with contextlib.suppress(OSError):
                stream.close()


def _drain_replies(buf: bytearray, request_ids: set[int], replies: dict[int, dict]) -> None:
    while (nl := buf.find(b"\n")) != -1:
        raw = bytes(buf[:nl])
        del buf[: nl + 1]
        if not raw.strip():
            continue
        message = json.loads(raw.decode())
        rid = message.get("id") if isinstance(message, dict) else None
        if type(rid) is int and rid in request_ids:
            replies[rid] = message


def read_rpc_replies(
    process: subprocess.Popen[bytes], request_ids: set[int], deadline: float
) -> dict[int, dict]:
    """Read newline-delimited JSON-RPC replies without buffered-read or partial-line hangs."""
    assert process.stdout is not None
    fd, buf, replies = process.stdout.fileno(), bytearray(), {}
    while len(replies) < len(request_ids):
        _drain_replies(buf, request_ids, replies)
        if len(replies) >= len(request_ids):
            return replies
        remaining = deadline - time.monotonic()
        if remaining <= 0 or not select.select([fd], [], [], remaining)[0]:
            raise TimeoutError("codex app-server did not answer in time")
        chunk = os.read(fd, 4096)
        if not chunk:
            raise ValueError("codex app-server exited before answering")
        buf.extend(chunk)
    return replies


def rpc_messages(requests: list[dict]) -> str:
    init_params = {
        "clientInfo": {"name": "slopmeister-doctor", "version": "1"},
        "capabilities": {"experimentalApi": True},
    }
    messages: list[dict] = [
        {"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": init_params},
        {"jsonrpc": "2.0", "method": "initialized", "params": {}},
        *requests,
    ]
    return "".join(json.dumps(item) + "\n" for item in messages)


def app_server_argv(binary: Path, sqlite_dir: Path, log_dir: Path) -> list[str]:
    flags = [
        "features.daemon_auto_start=false",
        "features.remote_plugin=false",
        "project_root_markers=[]",
        f"sqlite_home={json.dumps(str(sqlite_dir))}",
        f"log_dir={json.dumps(str(log_dir))}",
    ]
    return [str(binary), "app-server", *(item for flag in flags for item in ("-c", flag))]


def spawn_app_server(
    binary: Path, home: Path, codex_home: Path, dirs: tuple[Path, Path, Path, Path]
) -> subprocess.Popen[bytes]:
    tmp, ws, sqlite_dir, log_dir = dirs
    env = {
        "PATH": os.environ.get("PATH", ""),
        "HOME": str(home),
        "TMPDIR": str(tmp),
        "CODEX_HOME": str(codex_home),
        "GIT_ALLOW_PROTOCOL": "none",
        "GIT_TERMINAL_PROMPT": "0",
    }
    return subprocess.Popen(
        app_server_argv(binary, sqlite_dir, log_dir),
        cwd=ws,
        env=env,
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.DEVNULL,
        bufsize=0,
        start_new_session=True,
    )


def run_probe(
    binary: Path,
    home: Path,
    target: tuple[bytes, Path | None],
    *,
    extra: list[dict] | None = None,
    timeout: float = 30.0,
) -> dict[int, dict]:
    """Run hooks/list (plus optional extra RPCs) in a private temporary CODEX_HOME."""
    config_bytes, plugins_dir = target
    with tempfile.TemporaryDirectory(prefix="slopmeister-codex-hooks-") as scratch:
        base = Path(scratch)
        probe, tmp, ws, sqlite_dir, log_dir = (
            base / name for name in ("codex", "tmp", "ws", "sqlite", "logs")
        )
        for folder in (probe, tmp, ws, sqlite_dir, log_dir):
            folder.mkdir(mode=0o700)
        cfg = probe / "config.toml"
        cfg.write_bytes(config_bytes)
        cfg.chmod(0o600)
        if plugins_dir is not None:
            (probe / "plugins").symlink_to(plugins_dir, target_is_directory=True)
        process = spawn_app_server(binary, home, probe, (tmp, ws, sqlite_dir, log_dir))
        try:
            assert process.stdin is not None
            reqs = [
                {"jsonrpc": "2.0", "id": 2, "method": "hooks/list", "params": {"cwds": [str(ws)]}},
                *(extra or []),
            ]
            with contextlib.suppress(BrokenPipeError):
                process.stdin.write(rpc_messages(reqs).encode())
                process.stdin.flush()
            ids = {2, *(int(item["id"]) for item in (extra or []))}
            return read_rpc_replies(process, ids, time.monotonic() + timeout)
        finally:
            stop_group(process)
