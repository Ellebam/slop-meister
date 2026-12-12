"""Find agy and prove a worker's kickoff from agy's own conversation store."""

from __future__ import annotations

from contextlib import closing
from datetime import datetime
import os
from pathlib import Path
import shutil
import sqlite3

from slopmeister.launch.model import delivered
from slopmeister.session import context_meter

# agy wraps the typed prompt and appends its own metadata after the closing tag.
REQUEST, REQUEST_END = "<USER_REQUEST>\n", "\n</USER_REQUEST>"


class Blocked(ValueError):
    """An agy run that cannot start or cannot be proven, never a verdict on the subject."""


def binary(path: str | None = None) -> str:
    found = shutil.which("agy", path=path)
    if not found:
        raise Blocked("agy not found on PATH, install it as docs/agy.md describes")
    return found


def store(home: Path) -> Path:
    return home / context_meter.AGY_STORE


def _bound(root: Path, workspace: str, *, since: float = 0, only: str = "") -> list[str]:
    try:
        return context_meter.agy_bound(root, workspace, since=since, only=only)
    except sqlite3.Error as error:
        raise Blocked(f"agy store {root} is unreadable: {error}") from error


def prompt(content: object) -> str | None:
    if not isinstance(content, str) or not content.startswith(REQUEST):
        return None
    end = content.rfind(REQUEST_END)
    return content[len(REQUEST) : end] if end >= len(REQUEST) - 1 else None


def _seconds(value: object) -> float:
    try:
        return datetime.fromisoformat(str(value)).timestamp()
    except ValueError:
        return 0.0


def find(root: Path, workspace: Path, kickoff: str, since: float, only: str = "") -> dict:
    """The one conversation of this workspace, started after the launch, whose first prompt is
    the kickoff. The store keeps whole seconds, so the launch second itself counts. With only,
    just that confirmed conversation is read again."""
    real = os.path.realpath(workspace)
    matches = []
    for conversation in _bound(root, real, since=since, only=only):
        if only and conversation != only:
            continue
        # agy's compact transcript can truncate the kickoff before it reaches the launcher.
        with closing(context_meter.agy_rows(root, conversation, full=True)) as rows:
            first = next((row for row in rows if row.get("type") == "USER_INPUT"), None)
        if first is None or _seconds(first.get("created_at")) < int(since):
            continue
        if delivered(prompt(first.get("content")), kickoff):
            models = {
                row["model"]
                for row in context_meter.agy_rows(root, conversation)
                if row.get("type") == "PLANNER_RESPONSE" and isinstance(row.get("model"), str)
            }
            matches.append({"session": conversation, "directory": real, "models": sorted(models)})
    if len(matches) != 1:
        raise Blocked(
            f"{len(matches)} agy conversations in {real} carry the exact kickoff since the launch"
        )
    return matches[0]
