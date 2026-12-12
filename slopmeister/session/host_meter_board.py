"""Fail-closed decision-board checks for per-host metering across remote and local boards."""

from __future__ import annotations

import argparse
from collections.abc import Callable
from contextlib import closing
import os
from pathlib import Path
import re
import sqlite3

from slopmeister.session import board, launch_identity

RUN = re.compile(r"run_[A-Za-z0-9_-]{1,128}")


def active_boards() -> tuple[list[str], Path | None]:
    """Return live board names to query and any stopped local SQLite store to inspect."""
    args = argparse.Namespace(config=None, environment=None, run="", board=None)
    remote = board._remote_settings(args) is not None
    local_cfg = board.local.load()
    local_files = board.local.settings(local_cfg)
    has_socket = os.path.lexists(local_files["agent_socket"])
    has_cfg = os.path.lexists(Path.home() / board.local.SETTING)
    local_mode = local_cfg.get("mode") == "local" or (
        has_cfg and not remote and local_cfg.get("mode") != "remote"
    )
    boards = [*(["remote"] if remote else []), *(["local"] if local_mode or has_socket else [])]
    store = Path(local_files["store"])
    offline = store if "local" not in boards and os.path.lexists(store) else None
    return boards, offline


def _offline_store_clear(path: Path, run_id: str) -> bool:
    if path.is_symlink() or not launch_identity.regular_file(path.lstat(), owned=True):
        return False
    with closing(sqlite3.connect(path.as_uri() + "?mode=ro", uri=True)) as db:
        row = db.execute(
            "SELECT 1 FROM question WHERE run = ? AND environment = '' LIMIT 1", (run_id,)
        ).fetchone()
    return row is None


def _boards_ok(boards: list[str], offline: Path | None, run_id: str) -> bool:
    args = argparse.Namespace(config=None, environment=None, run=run_id, board=None)
    try:
        for name in boards:
            reply = board._ask(args, {"op": "list"}, name)
            questions = reply.get("questions") if isinstance(reply, dict) else None
            if not isinstance(questions, list) or questions:
                return False
        return offline is None or _offline_store_clear(offline, run_id)
    except Exception:
        return False


def clear(run_file: Path, read_private: Callable[[Path, int], str | None]) -> bool:
    """Confirm no configured or active decision board holds an open question for this Run."""
    try:
        boards, offline = active_boards()
    except OSError, ValueError:
        return False
    if not boards and offline is None:
        return True
    raw_run = read_private(run_file, 200)
    run_id = raw_run.strip() if raw_run else ""
    return bool(RUN.fullmatch(run_id)) and _boards_ok(boards, offline, run_id)
