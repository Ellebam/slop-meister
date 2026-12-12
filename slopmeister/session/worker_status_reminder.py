"""A bot manager's wake: its chat binding and the one-time Orca reminder for a due batch."""

from contextlib import suppress
import json
import os
from pathlib import Path
import re
import time

from slopmeister.session import launch_identity
from slopmeister.session import worker_status_read as status
from slopmeister.session.worker_status_progress import MINUTE

ORCA_ID = re.compile(r"[a-zA-Z0-9_-]{1,128}")
RECORD_LIMIT = 64 * 1024
# Orca places a bot's reminder in the chat this names, so a bot's timer keeps it.
CHAT = "ORCA_AGENT_SESSION_ID"
# A reminder needs neither, so a bot's timer runs without them.
DROPPED = ("ORCA_TERMINAL_HANDLE", "ORCA_BOT_TOOLS_TOKEN")
REMINDER = "Worker stall check"
PROMPT = (
    "A worker you watch may be stalled or past the compaction limit. Read "
    ".slopmeister-tmp/worker-watch/due.json in your folder and verify each worker in it as "
    "plot-session's Manage sessions says before you act. For an item with review redispatch, "
    "over-limit or count-unknown, act as Automatic context redispatch says. Its owner field names "
    "who restarts the worker, and host:local does that by itself."
)
STALLS = ("nudge", "escalate")


def own_chat(chats: dict, name: str) -> bool:
    """Orca resolves the calling chat's bot itself, so this binds the caller to the bot."""
    listing = chats.get("result")
    listing = listing if isinstance(listing, dict) else {}
    rows = listing.get("chats")
    if chats.get("ok") is not True or not isinstance(rows, list) or listing.get("bot") != name:
        return False
    return sum(isinstance(row, dict) and row.get("self") is True for row in rows) == 1


def bot_record(workspace: Path) -> str | None:
    try:
        descriptor = launch_identity.open_nofollow(workspace / "bot.json")
    except OSError:
        return None
    with os.fdopen(descriptor, "rb") as stream:
        safe = launch_identity.regular_file(os.fstat(stream.fileno()), owned=True)
        content = stream.read(RECORD_LIMIT + 1) if safe else b""
    try:
        record = json.loads(content) if len(content) <= RECORD_LIMIT else None
    except ValueError:
        return None
    identity = record.get("id") if isinstance(record, dict) else None
    return identity if isinstance(identity, str) and identity else None


def stored(directory: Path) -> tuple[dict, str | None]:
    try:
        notice = launch_identity.private_json(directory / "due.json", "due notice")
    except FileNotFoundError:
        return {}, None
    except ValueError as error:
        raise status.ReadError("due notice is unsafe") from error
    reminder = notice.get("reminder")
    valid = isinstance(reminder, str) and ORCA_ID.fullmatch(reminder)
    return notice, reminder if valid else None


def pending(binary: str, directory: Path) -> dict:
    """The unread notice and its reminder id, or an empty notice once the reminder has run."""
    notice, reminder = stored(directory)
    if not reminder:
        return {}
    with suppress(status.ReadError):
        shown = status.read_json(
            [binary, "automations", "show", reminder, "--environment", "local", "--json"]
        )
        result = shown.get("result")
        automation = result.get("automation") if isinstance(result, dict) else None
        found = automation.get("id") if isinstance(automation, dict) else None
        # An expired reminder can still answer ok, so only its own ID shows it pending.
        if shown.get("ok") is True and found == reminder:
            return notice
    # An unanswered listing raises, so the batch stays for the timer's next try.
    return notice if listed(binary, reminder) else {}


def create(binary: str, bot: str) -> str:
    stamp = (status.now_ms() + MINUTE) // 1000
    reply = status.read_json(
        [
            binary,
            "automations",
            "create",
            "--environment",
            "local",
            "--name",
            REMINDER,
            "--bot",
            bot.removeprefix("bot:"),
            "--once",
            "--by",
            time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime(stamp)),
            "--prompt",
            PROMPT,
            "--json",
        ]
    )
    result = reply.get("result")
    automation = result.get("automation") if isinstance(result, dict) else None
    reminder = automation.get("id") if isinstance(automation, dict) else None
    if reply.get("ok") is not True or not isinstance(reminder, str):
        raise status.ReadError("watch reminder was not accepted")
    if not ORCA_ID.fullmatch(reminder):
        raise status.ReadError("unknown watch reminder")
    return reminder


def listed(binary: str, reminder: str) -> bool:
    """Orca reports a reminder that already ran like any failure, so its absence is listed."""
    listing = status.read_json([binary, "automations", "list", "--environment", "local", "--json"])
    result = listing.get("result")
    rows = result.get("automations") if isinstance(result, dict) else None
    # A row without its ID may be the reminder, so it leaves the reminder's absence unknown.
    whole = isinstance(rows, list) and all(isinstance(row, dict) for row in rows)
    ids = [row.get("id") for row in rows] if whole else []
    if listing.get("ok") is not True or not whole or not all(isinstance(i, str) and i for i in ids):
        raise status.ReadError("watch reminders were not listed")
    return reminder in ids


def removed(binary: str, reminder: str) -> str:
    """`unsent` when Orca dropped it before its run, `sent` when it had run, else empty."""
    with suppress(status.ReadError):
        reply = status.read_json(
            [binary, "automations", "remove", reminder, "--environment", "local", "--json"]
        )
        if reply.get("ok") is True:
            return "unsent"
    try:
        return "" if listed(binary, reminder) else "sent"
    except status.ReadError:
        return ""


def publish(directory: Path, reminder: str, workers: dict) -> None:
    body = {"reminder": reminder, "workers": list(workers.values())}
    launch_identity.replace_bytes(directory / "due.json", json.dumps(body).encode(), mode=0o600)


def remind(binary: str, bot: str, due: list[dict], directory: Path) -> None:
    # A reminder that already ran may wake the bot only after this batch, so every listed item
    # stays in the notice until the watch stops.
    unread, _ = stored(directory)
    notice = pending(binary, directory)
    workers = {
        # A worker can be stalled and past the limit, and its owner needs both.
        (item["host"], item["workspace"], item["orcaSessionId"], item["review"] in STALLS): item
        for item in [*unread.get("workers", []), *due]
    }
    if notice:
        try:
            publish(directory, notice["reminder"], workers)
        except OSError:
            # The old notice stays whole, so the timer delivers this batch on its next try.
            raise status.ReadError("due notice was not updated") from None
        # The reminder can run before the write lands, so a batch it missed gets a new one.
        if pending(binary, directory):
            return
    reminder = create(binary, bot)
    try:
        publish(directory, reminder, workers)
    except OSError, status.ReadError:
        removed(binary, reminder)
        raise status.ReadError("due notice was not written") from None


def cancel(binary: str, directory: Path) -> list[dict]:
    """Keep the notice and its id until Orca no longer holds the reminder, so a stop can retry.
    Returns the items of a reminder that never ran, because their owner was not told. Items of an
    earlier reminder can be among them, and a second wake is better than none."""
    notice, reminder = stored(directory)
    outcome = removed(binary, reminder) if reminder else "sent"
    if not outcome:
        raise status.ReadError("watch reminder was not removed")
    (directory / "due.json").unlink(missing_ok=True)
    return notice.get("workers", []) if outcome == "unsent" else []
