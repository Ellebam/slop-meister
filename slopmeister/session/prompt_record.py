"""Tell a managed worker's manager that the worker's native permission dialog is open.

`notice` is the PermissionRequest hook of Claude Code and Codex. In a session the launcher started
with a manager route, it mails that manager bot a status notice that names only the workspace.
Tool input can carry credentials, so it stays in the native dialog, where the operator inspects
and decides the request. A manager on a paired host gets the same notice through that Orca
environment. The hook prints nothing, so it never decides the prompt.
"""

import contextlib
import json
import os
from pathlib import Path
import re
import stat
import subprocess
import sys

from slopmeister.session import launch_identity

# Inherited Orca selectors would send the notice to another runtime. The op library holds only
# this module and launch_identity, so this repeats REMOTE_SELECTORS of the launch terminal module.
REMOTE_SELECTORS = ("ORCA_ENVIRONMENT", "ORCA_PAIRING_CODE")
# Canonical bot address stored in routes, hooks and board (safe id or simple name; digit IDs ok).
BOT = re.compile(r"bot:[A-Za-z0-9][A-Za-z0-9_-]{0,63}")
# Human-facing bot selector accepted before live Orca resolution (spaces/signs ok, no colons).
BOT_INPUT = re.compile(r"bot:[^\x00-\x1f\x7f:\s-](?:[^\x00-\x1f\x7f:]{0,126}[^\x00-\x1f\x7f:\s])?")
ENVIRONMENT = re.compile(r"[a-z0-9][a-z0-9-]{0,63}")
ROUTE = re.compile(rf"(?:({ENVIRONMENT.pattern}):)?({BOT.pattern})")
# The launcher sets it only for launches whose prompts wait for a person, never for Codex's
# automatic reviewer, because the hook runs before that reviewer and would mail every action.
ROUTE_VARIABLE = "SLOPMEISTER_PROMPT_ROUTE"
PAYLOAD_LIMIT = 1024 * 1024
ORCAS = ("/usr/bin/orca-ide", "/Applications/Orca.app/Contents/Resources/bin/orca")
# Below the registered hook timeout of 10 seconds, so the hook ends itself.
SEND_SECONDS = 8
SUBJECT = "Permission prompt waiting"
USAGE = "usage: slopmeister-prompt notice"


def local_env() -> dict[str, str]:
    """Keep local Orca calls on this host even inside a remote terminal."""
    return {key: value for key, value in os.environ.items() if key not in REMOTE_SELECTORS}


def local_bots(listing: dict) -> list[dict] | None:
    """This host's Orca bots, None for an unreadable list. This host's list also carries each
    paired host's bots, marked with their server. A row that is no object may be any bot, so it
    makes the list unreadable."""
    bots = listing.get("bots")
    if not isinstance(bots, list) or not all(isinstance(bot, dict) for bot in bots):
        return None
    return [bot for bot in bots if "server" not in bot]


def parse_route(value: object, *, allow_display: bool = False) -> tuple[str | None, str] | None:
    """Split `[<environment>:]bot:<name-or-id>`, checking local `bot:` before any paired prefix."""
    if not isinstance(value, str):
        return None
    pattern = BOT_INPUT if allow_display else BOT
    if pattern.fullmatch(value):
        return None, value
    environment, colon, address = value.partition(":")
    if (
        colon
        and environment not in ("local", "bot")
        and ENVIRONMENT.fullmatch(environment)
        and pattern.fullmatch(address)
    ):
        return environment, address
    return None


def match_bots(bots: list[dict], selector: str) -> list[dict]:
    """Every bot row whose exact id or display name matches `selector`."""
    return [bot for bot in bots if bot.get("id") == selector or bot.get("name") == selector]


def ambiguous_hint(matches: list[dict]) -> str:
    """Candidate `bot:<id>` list for an ambiguity refusal, or empty when no valid IDs exist."""
    ids = [bot["id"] for bot in matches if isinstance(bot.get("id"), str) and bot["id"]]
    return f" ({', '.join(f'bot:{i}' for i in ids)})" if ids else ""


def route() -> tuple[str | None, str] | None:
    """The manager bot's paired environment, None on this host, and its bot address."""
    return parse_route(os.environ.get(ROUTE_VARIABLE, ""))


def orca() -> str | None:
    return next(
        (path for path in (os.environ.get("PLOT_SESSION_ORCA", ""), *ORCAS)
         if path and os.access(path, os.X_OK)),
        None,
    )  # fmt: skip


def _private_directory(directory: Path) -> None:
    info = os.lstat(directory)
    if not stat.S_ISDIR(info.st_mode) or info.st_uid != os.getuid() or info.st_mode & 0o077:
        raise ValueError("directory is not owned and private")


def notice() -> None:
    """Without a manager route, or for another session's request, nothing is sent."""
    routed, handle, binary = route(), os.environ.get("ORCA_TERMINAL_HANDLE", ""), orca()
    if routed is None or not handle or binary is None:
        return
    workspace = Path(os.environ.get("CLAUDE_PROJECT_DIR") or os.getcwd())
    identity = launch_identity.read(workspace)
    raw = sys.stdin.buffer.read(PAYLOAD_LIMIT + 1)
    request = json.loads(raw) if len(raw) <= PAYLOAD_LIMIT else None
    if not isinstance(request, dict) or request.get("session_id") != identity["session_id"]:
        return
    environment, bot = routed
    command = [binary, "orchestration", "send", *(["--on", environment] if environment else [])]
    # Orca delivers mail to a bot only as a status message, which starts a bot turn.
    command += ["--from", handle, "--to", bot, "--type", "status", "--subject", SUBJECT]
    body = (
        f"A native permission prompt waits in {workspace.name}. "
        "Open that worker's native dialog to inspect the action."
    )
    subprocess.run(
        [*command, "--body-file", "-", "--json"],
        input=body.encode(),
        env=local_env(),
        capture_output=True,
        timeout=SEND_SECONDS,
        check=False,
    )


def main(argv: list[str]) -> int:
    if argv != ["notice"]:
        print(USAGE, file=sys.stderr)
        return 2
    # The notice only informs, so whatever fails leaves the prompt to the client.
    with contextlib.suppress(Exception):
        notice()
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
