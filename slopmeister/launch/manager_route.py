"""A managed worker's manager route, read from Orca's live bot listing.

Only an Orca bot manages a worker. A prompt notice never takes an address from kickoff or issue
text, and never goes to a bot the host does not list.
"""

from __future__ import annotations

import os

from slopmeister.errors import SlopmeisterError
from slopmeister.launch import terminal
from slopmeister.launch.model import die
from slopmeister.session import prompt_record


def resolve(managed_by: str) -> str:
    if prompt_record.BOT.fullmatch(managed_by):
        return _bot(managed_by)
    environment, _, name = managed_by.partition(":")
    if prompt_record.BOT.fullmatch(name):
        return f"{environment}:{_bot(name, environment)}"
    raise die(f"--managed-by {managed_by}: only an Orca bot manages a worker, name it bot:<name>")


def _where(environment: str | None) -> tuple[tuple[str, ...], dict[str, str] | None]:
    """Orca arguments for a paired host, or this host's environment without an inherited selector
    that would move the read to another host."""
    if environment:
        return ("--environment", environment), None
    return (), {k: v for k, v in os.environ.items() if k not in terminal.REMOTE_SELECTORS}


def _bots(environment: str | None) -> list:
    where, env = _where(environment)
    bots = prompt_record.local_bots(
        terminal.orca("bot", "list", *where, env=env, checked=True) or {}
    )
    names = [bot.get("name") for bot in bots or []]
    # A row without its name may be the manager, so it leaves the manager's absence unknown.
    if bots is None or not all(isinstance(name, str) and name for name in names):
        raise SlopmeisterError("unreadable_reply")
    return names


def _bot(address: str, environment: str | None = None) -> str:
    """A bot manager must be one of that host's Orca bots, so a prompt never mails a stranger."""
    name = address.removeprefix("bot:")
    shown = f"{environment}:{address}" if environment else address
    try:
        names = _bots(environment)
    except SlopmeisterError as error:
        raise die(f"--managed-by {shown}: Orca did not list its bots: {error}") from None
    if name not in names:
        host = f"paired Orca '{environment}'" if environment else "this host"
        raise die(f"--managed-by {shown}: no Orca bot named {name} on {host}")
    return address


def live(route: str) -> bool:
    """Whether a saved manager route still names one of its host's bots, checked as a launch
    checks it. An Orca failure proves nothing, so the redispatch stops instead of launching
    without it."""
    found = prompt_record.ROUTE.fullmatch(route)
    environment, address = found[1], found[2]
    try:
        return address.removeprefix("bot:") in _bots(environment)
    except SlopmeisterError as error:
        raise die(f"Orca did not show saved manager route {route}: {error}; retry") from None
