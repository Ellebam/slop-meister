"""A bot's own check at the end of its turn in its Home Chat. Past the limit it starts the bot's
nightly soft reset early, so a long chat does not wait for the night."""

import os
from pathlib import Path
import sqlite3

from slopmeister.session import context_meter, prompt_record
from slopmeister.session import worker_status_read as status
from slopmeister.session.worker_status_reminder import bot_record

LIMIT = 20
RESET = "Nightly soft reset"
# The turn that runs this check has just written the chat's log.
SINCE = 3600
RUNS = 20
# Orca's final run states. Of these, only a completed run started a reset.
FINAL = (
    "completed",
    "dispatch_failed",
    "skipped_precheck",
    "skipped_missed",
    "skipped_unavailable",
    "skipped_needs_interactive_auth",
)


class Unknown(ValueError):
    """A static diagnostic safe to report without Orca's output."""


def _orca(*args: str) -> dict:
    binary = prompt_record.orca()
    if binary is None:
        raise Unknown("Orca CLI unavailable")
    found = status.read_json([binary, *args, "--environment", "local", "--json"])
    if found.get("ok") is not True or not isinstance(found.get("result"), dict):
        raise Unknown(f"orca {' '.join(args[:2])} unavailable")
    return found["result"]


def _rows(value: object) -> list[dict]:
    if not isinstance(value, list) or not all(isinstance(row, dict) for row in value):
        raise Unknown("unknown Orca listing")
    return value


def home(workspace: Path) -> tuple[dict, dict, list[dict]]:
    """The bot whose record this folder holds, its calling Home Chat and all its chats. Orca
    resolves the calling chat's bot itself, so another bot's chat or folder never passes."""
    identity = bot_record(workspace)
    bots = prompt_record.local_bots(_orca("bot", "list"))
    listing = _orca("bot", "chats", "--all")
    chats = _rows(listing.get("chats"))
    named = [bot for bot in bots or [] if bot.get("id") == identity]
    callers = [chat for chat in chats if chat.get("self") is True]
    if (
        identity is None
        or len(named) != 1
        or not isinstance(listing.get("bot"), str)
        or not listing["bot"]
        or named[0].get("name") != listing["bot"]
    ):
        raise Unknown("this folder is not the calling bot's")
    if (
        len(callers) != 1
        or callers[0].get("home") is not True
        or not isinstance(callers[0].get("id"), str)
        or not callers[0]["id"]
    ):
        raise Unknown("not the bot's Home Chat")
    return named[0], callers[0], chats


def count(workspace: Path, bot: dict, chats: list[dict]) -> int:
    if bot.get("agent") == "claude":
        session = os.environ.get("CLAUDE_CODE_SESSION_ID")
        if not session:
            raise Unknown("no Claude session")
        meter = context_meter.read(None, since=SINCE)
        found = context_meter.match(meter, "claude", str(workspace), session, live=False)
    elif bot.get("agent") == "antigravity":
        # agy records no chat, so its newest conversation is the Home Chat only while it is alone.
        if sum(chat.get("closed") is not True for chat in chats) != 1:
            raise Unknown("the agy bot has another open chat")
        root = Path.home() / context_meter.AGY_STORE
        try:
            bound = context_meter.agy_bound(root, os.path.realpath(workspace))
            found = context_meter.agy_count(root, workspace, bound[-1]) if bound else None
        except sqlite3.Error as error:
            raise Unknown("agy store unreadable") from error
    else:
        raise Unknown("unknown bot agent")
    if not isinstance(found, int):
        raise Unknown(f"no count: {found}")
    return found


def automation(bot: str) -> str:
    listed = _rows(_orca("automations", "list").get("automations"))
    found = [
        item.get("id")
        for item in listed
        if isinstance(item.get("bot"), dict)
        and item["bot"].get("botId") == bot
        and str(item.get("name", "")).startswith(RESET)
    ]
    if len(found) != 1 or not isinstance(found[0], str):
        raise Unknown("not exactly one nightly soft reset")
    return found[0]


def decide(workspace: Path, questions_clear: bool) -> dict:
    bot, chat, chats = home(workspace)
    found = count(workspace, bot, chats)
    if found <= LIMIT:
        return {"action": "continue", "compactions": found}
    if not questions_clear:
        return {"action": "protected", "compactions": found}
    reset = automation(bot["id"])
    runs = _rows(_orca("automations", "runs", "--id", reset, "--limit", str(RUNS)).get("runs"))
    # A started run, or one that already reset from this chat, is never started twice.
    if any(
        run.get("status") not in FINAL
        or run.get("status") == "completed"
        and run.get("chatSessionId") == chat.get("id")
        for run in runs
    ):
        return {"action": "already-reset", "compactions": found}
    try:
        _orca("automations", "run", "--id", reset)
    except (Unknown, status.ReadError) as error:
        # Orca may have queued it anyway, which the next check reads as already-reset.
        raise Unknown("reset start uncertain") from error
    return {"action": "reset", "compactions": found}
