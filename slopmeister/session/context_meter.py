"""Read compaction counts through the Context Meter plugin, the one count every side uses, and
for agy, which writes no log the plugin reads, from agy's own conversation store."""

from collections.abc import Generator
from contextlib import closing
from datetime import UTC, datetime
import json
import os
from pathlib import Path
import re
import sqlite3
import subprocess
import threading
from typing import Any
from urllib.parse import unquote, urlparse

from slopmeister.session import process_tree

PLUGIN = "ellebam.context-meter"
# Orca keeps plugins under Application Support on the Mac and under ~/.config on Linux.
FOLDERS = ("Library/Application Support/orca/plugins", ".config/orca/plugins")
HOST = re.compile(r"[a-zA-Z0-9][a-zA-Z0-9._-]*")
# A worker past this many compactions is redispatched, by itself or by its recovery owner.
COMPACTIONS = 3
AGY_STORE = ".gemini/antigravity-cli"
# The id names a folder under the store, so only agy's own UUID form is read.
CONVERSATION = re.compile(r"[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}")
TRANSCRIPT = ".system_generated/logs/transcript.jsonl"
FULL_TRANSCRIPT = ".system_generated/logs/transcript_full.jsonl"
# agy opens the conversation it continues after a compaction with this system checkpoint.
COMPACTION = "# Resuming from a compaction"


def reader(home: Path) -> Path | None:
    """The newest installed reader, since Orca keeps earlier plugin versions beside it."""
    found = [r for folder in FOLDERS for r in (home / folder / PLUGIN).glob("*/src/reader.mjs")]
    return max(found, key=lambda p: p.stat().st_mtime) if found else None


def _capture_bounded(argv: list[str], timeout: float) -> bytes:
    """Bounded subprocess capture for callers that need a shorter timeout than process_tree."""
    limit = process_tree.MAX_OUTPUT_BYTES
    with subprocess.Popen(
        argv, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL
    ) as process:
        timer = threading.Timer(timeout, process.kill)
        timer.start()
        try:
            output = process.stdout.read(limit + 1) if process.stdout else b""
            if len(output) > limit:
                process.kill()
            code = process.wait()
        finally:
            timer.cancel()
    if code or len(output) > limit:
        raise process_tree.ReadError("process read unavailable")
    return output


def read(
    host: str | None, *, since: int | None = None, timeout: float | None = None
) -> dict | None:
    """The live agents of this machine or of `host`, or the logs of the last `since` seconds."""
    host = None if host == "local" else host
    path = reader(Path.home())
    if path is None or (host is not None and not HOST.fullmatch(host)):
        return None
    mode = ["--since", str(since)] if since else ["--live"]
    argv = ["node", str(path), "--json", *mode, *(["--host", host] if host else [])]
    try:
        raw = process_tree.capture(argv) if timeout is None else _capture_bounded(argv, timeout)
        meter = json.loads(raw)
    except OSError, ValueError, process_tree.ReadError:
        return None
    return meter if isinstance(meter, dict) else None


def _integer(value: Any) -> bool:
    return type(value) is int and value >= 0


def match(
    meter: dict | None, tool: str, workspace: str, session: str | None = None, *, live: bool = True
) -> int | str:
    """The compaction count of the one row of this tool in this workspace, else the reason."""
    known = (
        isinstance(meter, dict)
        and meter.get("schema") == 1
        and _integer(meter.get("schema"))
        and meter.get("available") is True
        and meter.get("complete") is True
        and (meter.get("live") is True or not live)
        and _integer(meter.get("malformed"))
        and meter.get("malformed") == 0
        and isinstance(meter.get("sessions"), list)
    )
    if not known:
        return "unavailable-meter"
    rows = [
        s
        for s in meter["sessions"]
        if isinstance(s, dict)
        and (session is None or s.get("sessionId") == session)
        and s.get("client") == tool
        and s.get("workspace") == Path(workspace).name
    ]
    if len(rows) != 1:
        return "unknown-session"
    row = rows[0]
    figures = row.get("context", {})
    compaction = row.get("compactions", {})
    count = compaction.get("count") if isinstance(compaction, dict) else None
    # A live agent without a log yet gets a row with no figures, which proves no count.
    valid = (
        isinstance(figures, dict)
        and all(_integer(figures.get(k)) for k in ("current", "peak", "window"))
        and figures.get("window", 0) > 0
        and figures["peak"] >= figures["current"]
        and _integer(count)
        and isinstance(row.get("model"), str)
        and bool(row["model"].strip())
    )
    return count if valid and isinstance(count, int) else "unknown-figures"


def count(meter: dict | None, tool: str, workspace: str) -> int | None:
    found = match(meter, tool, workspace)
    return found if isinstance(found, int) else None


def agy_bound(root: Path, workspace: str, *, since: float = 0, only: str = "") -> list[str]:
    """Only the ids of conversations whose workspace is this one, oldest first. An unreadable
    store raises sqlite3.Error."""
    found = agy_workspaces(root, since=since, only=only)
    return [c for c, paths in found.items() if workspace in paths]


def agy_workspaces(root: Path, *, since: float = 0, only: str = "") -> dict[str, list[str]]:
    """Each conversation's workspaces in the order agy lists them, oldest conversation first,
    limited to one conversation or to those modified since a time. An unreadable store raises
    sqlite3.Error."""
    database = root / "conversation_summaries.db"
    with closing(sqlite3.connect(database.as_uri() + "?mode=ro", uri=True)) as db:
        if only:
            rows = db.execute(
                "select conversation_id, workspace_uris from conversation_summaries"
                " where conversation_id = ?",
                (only,),
            ).fetchall()
        elif since > 0:
            cutoff = datetime.fromtimestamp(int(since), tz=UTC).strftime("%Y-%m-%d %H:%M:%S")
            rows = db.execute(
                "select conversation_id, workspace_uris from conversation_summaries"
                " where replace(last_modified_time, 'T', ' ') >= ?"
                " order by replace(last_modified_time, 'T', ' ')",
                (cutoff,),
            ).fetchall()
        else:
            rows = db.execute(
                "select conversation_id, workspace_uris from conversation_summaries"
                " order by last_modified_time"
            ).fetchall()
    found = {}
    for conversation, uris in rows:
        try:
            listed = json.loads(uris or "[]")
        except TypeError, ValueError:
            continue
        if not isinstance(listed, list) or not isinstance(conversation, str):
            continue
        if CONVERSATION.fullmatch(conversation):
            paths = filter(None, map(_file_path, listed))
            found[conversation] = list(dict.fromkeys(paths))
    return found


def _file_path(uri: object) -> str | None:
    """A malformed binding names no workspace and leaves the rest of the store readable."""
    if not isinstance(uri, str) or not uri.startswith("file://"):
        return None
    try:
        return unquote(urlparse(uri).path)
    except ValueError:
        return None


def agy_rows(root: Path, conversation: str, *, full: bool = False) -> Generator[dict]:
    path = root / "brain" / conversation / (FULL_TRANSCRIPT if full else TRANSCRIPT)
    try:
        stream = path.open(errors="replace")
    except FileNotFoundError:
        return
    with stream:
        for line in stream:
            try:
                row = json.loads(line)
            except ValueError:
                continue
            if isinstance(row, dict):
                yield row


def agy_count(root: Path, workspace: Path, session: str) -> int | None:
    """Only a conversation bound to this workspace counts, an unbound one has no count."""
    if session not in agy_bound(root, os.path.realpath(workspace)):
        return None
    # Without its transcript, a conversation shows no compactions but proves no count.
    if not (root / "brain" / session / TRANSCRIPT).is_file():
        return None
    done = ("CHECKPOINT", "SYSTEM", "DONE")
    return sum(
        1
        for row in agy_rows(root, session)
        if (row.get("type"), row.get("source"), row.get("status")) == done
        and str(row.get("content")).startswith(COMPACTION)
    )
