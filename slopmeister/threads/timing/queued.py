"""Tickets that this host's bot managers queue, with durations of earlier same-plot sessions."""

from dataclasses import dataclass
import json
import os
from pathlib import Path
import re
import stat
from statistics import median

from slopmeister.claims import evidence, github
from slopmeister.session import launch_identity
from slopmeister.session.prompt_record import BOT, BOT_INPUT, local_bots
from slopmeister.session.worker_status_reminder import bot_record
from slopmeister.threads.timing.history import LOOKBACK_SECONDS
from slopmeister.threads.timing.stages import stage_changes

BOTS = ".orca/bots"
LANES = "lanes.json"
LIMIT = 64 * 1024
NAME = re.compile(r"[a-zA-Z0-9][a-zA-Z0-9_.:-]{0,127}")
TICKET = re.compile(r"([A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+)#([1-9][0-9]{0,8})")
# Only the operator's own GitHub repositories are known not to be client repositories.
OWNER_VARIABLE = "SLOPMEISTER_GITHUB_OWNER"


@dataclass(frozen=True)
class Declaration:
    manager: str
    # (lane, position, ticket key, plot) in lane order, None when unknown.
    entries: tuple[tuple[str, int, str, str], ...] | None


def bounded_json(path: Path) -> object:
    with os.fdopen(launch_identity.open_nofollow(path), "rb") as stream:
        if not launch_identity.regular_file(os.fstat(stream.fileno()), owned=True):
            raise ValueError("not a regular file")
        content = stream.read(LIMIT + 1)
    if len(content) > LIMIT:
        raise ValueError("file over limit")
    return json.loads(content)


def ticket_key(value: object) -> str | None:
    """One form for comparing tickets, because GitHub repository names ignore case."""
    match = TICKET.fullmatch(value) if isinstance(value, str) else None
    return f"{match[1].lower()}#{int(match[2])}" if match else None


def _git_dir(workspace: Path) -> Path:
    """Read without running Git, because one live reading covers every session on the host."""
    marker = workspace / ".git"
    if stat.S_ISDIR(marker.lstat().st_mode):
        return marker
    with os.fdopen(launch_identity.open_nofollow(marker), "rb") as stream:
        value = stream.read(4096).decode().strip()
    if not value.startswith("gitdir: "):
        raise ValueError("not a worktree")
    return (workspace / value.removeprefix("gitdir: ")).resolve()


def live_ticket(workspace: Path) -> str | None:
    try:
        receipt = bounded_json(_git_dir(workspace) / evidence.RECEIPT)
        if not isinstance(receipt, dict):
            return None
        return ticket_key(f"{receipt['repository']}#{github.issue_number(receipt['issue'])}")
    except OSError, ValueError, KeyError, TypeError, RecursionError:
        return None


def public(key: str | None, pattern: re.Pattern | None) -> str | None:
    owner = os.environ.get(OWNER_VARIABLE, "").strip().lower()
    if key is None or pattern is None or not owner or key.split("/", 1)[0] != owner:
        return None
    return None if pattern.search(key) else key


def _entries(folder: Path, plots: set[str]) -> tuple[tuple[str, int, str, str], ...]:
    value = bounded_json(folder / LANES)
    if not isinstance(value, dict):
        raise ValueError("invalid lane declaration")
    version = value.get("version")
    if type(version) is not int or version != 1:
        raise ValueError("invalid lane declaration")
    if not isinstance(value.get("lanes"), list):
        raise ValueError("invalid lanes")
    found, seen = [], set()
    for lane in value["lanes"]:
        name = lane.get("lane") if isinstance(lane, dict) else None
        tickets = lane.get("tickets") if isinstance(lane, dict) else None
        if not (isinstance(name, str) and NAME.fullmatch(name)) or not isinstance(tickets, list):
            raise ValueError("invalid lane")
        for position, ticket in enumerate(tickets, 1):
            key = ticket_key(ticket.get("ticket")) if isinstance(ticket, dict) else None
            plot = ticket.get("plot") if isinstance(ticket, dict) else None
            if key is None or key in seen or plot not in plots:
                raise ValueError("invalid ticket")
            seen.add(key)
            found.append((name, position, key, plot))
    return tuple(found)


def _record(folder: Path) -> str | None:
    try:
        return bot_record(folder) if folder.is_dir() else None
    except RecursionError:
        return None


def declarations(home: Path, plots: set[str], listing: object) -> list[Declaration] | None:
    """Each local bot's lanes from the one folder Orca's bot record binds to it."""
    bots = local_bots(listing) if isinstance(listing, dict) else None
    if bots is None:
        return None
    try:
        records = {folder: _record(folder) for folder in (home / BOTS).iterdir()}
    except OSError:
        records = {}
    found = []
    for bot in bots:
        name, identity = bot.get("name"), bot.get("id")
        if not isinstance(name, str) or not isinstance(identity, str) or not identity:
            continue
        if BOT.fullmatch(f"bot:{name}"):
            manager = f"bot:{name}"
        elif BOT_INPUT.fullmatch(f"bot:{name}") and BOT.fullmatch(f"bot:{identity}"):
            manager = f"bot:{identity}"
        else:
            continue
        owned = [folder for folder, record in records.items() if record == identity]
        try:
            entries = _entries(owned[0], plots) if len(owned) == 1 else None
        except OSError, ValueError, TypeError, AttributeError, RecursionError:
            entries = None
        found.append(Declaration(manager, entries))
    return found


def _durations(plot: str, context: dict) -> list[float]:
    """Seconds from start to the acceptance-ready handoff of earlier same-plot sessions."""
    durations = []
    for session in context["history"]:
        if session.cwd in context["active"] or session.plot != plot:
            continue
        finish = dict((name, when) for when, name in stage_changes(session)).get("accept")
        if finish is not None and finish >= context["now"] - LOOKBACK_SECONDS:
            durations.append(finish - min(session.activity))
    return durations


def rows(declared: list[Declaration], context: dict) -> list[dict]:
    """context holds host, now, history, complete, active workspaces, live tickets, pattern."""
    pattern, found, by_plot = context["pattern"], [], {}
    for declaration in sorted(declared, key=lambda item: item.manager):
        base = {
            "kind": "queued",
            "host": _label(context["host"], pattern),
            "manager": _label(declaration.manager, pattern),
            "observed_at": round(context["now"]),
            "state": "unknown",
            "lane": None,
            "position": None,
            "ticket": None,
            "plot": None,
            "expected_seconds": None,
            "estimate_sessions": None,
        }
        if declaration.entries is None:
            found.append(base)
            continue
        for lane, position, key, plot in declaration.entries:
            if key in context["tickets"]:
                continue
            if plot not in by_plot:
                by_plot[plot] = _durations(plot, context)
            durations = by_plot[plot]
            row = base | {"lane": _label(lane, pattern), "position": position}
            row |= {"ticket": public(key, pattern), "plot": _label(plot, pattern)}
            if durations or context["complete"]:
                row |= {"state": "known", "estimate_sessions": len(durations)}
                row["expected_seconds"] = round(median(durations)) if durations else None
            found.append(row)
    return found


def _label(value: str, pattern: re.Pattern | None) -> str | None:
    if pattern is None or not NAME.fullmatch(value):
        return None
    return None if pattern.search(value) else value
