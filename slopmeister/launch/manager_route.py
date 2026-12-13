"""A managed worker's manager route, read from Orca's live bot listing.

Only an Orca bot manages a worker. A prompt notice never takes an address from kickoff or issue
text, and never goes to a bot the host does not list.
"""

from __future__ import annotations

import os

from slopmeister.errors import SlopmeisterError
from slopmeister.launch import terminal
from slopmeister.launch.model import Stop, die
from slopmeister.session import prompt_record, remote_ssh


def resolve(managed_by: str) -> str:
    parsed = prompt_record.parse_route(managed_by, allow_display=True)
    if parsed is None:
        raise die(
            f"--managed-by {managed_by}: only an Orca bot manages a worker, "
            "name it bot:<name-or-id>"
        )
    environment, address = parsed
    if environment:
        return f"{environment}:{_bot(address, environment)}"
    return _bot(address)


def _where(environment: str | None) -> tuple[tuple[str, ...], dict[str, str] | None]:
    """Orca arguments for a paired host, or this host's environment without an inherited selector
    that would move the read to another host."""
    if environment:
        return ("--environment", environment), None
    return (), {k: v for k, v in os.environ.items() if k not in terminal.REMOTE_SELECTORS}


def _listing(environment: str | None) -> dict:
    where, env = _where(environment)
    listing = terminal.orca("bot", "list", *where, env=env, checked=True) or {}
    if not isinstance(listing, dict) or prompt_record.local_bots(listing) is None:
        raise SlopmeisterError("unreadable_reply")
    return listing


def _local(listing: dict) -> list[dict]:
    bots = prompt_record.local_bots(listing)
    if bots is None:
        raise SlopmeisterError("unreadable_reply")
    for bot in bots:
        name = bot.get("name")
        bot_id = bot.get("id")
        # A row without its name (or with a malformed id) leaves a match unknown.
        if not isinstance(name, str) or not name:
            raise SlopmeisterError("unreadable_reply")
        if bot_id is not None and (not isinstance(bot_id, str) or not bot_id):
            raise SlopmeisterError("unreadable_reply")
    return bots


def _paired(listing: dict, selector: str) -> list[tuple[str, str | None]]:
    """Paired `(environment, id)` rows in this host's list that carry this name or id.
    A server that is not a valid environment name is never taken as one."""
    found: set[tuple[str, str | None]] = set()
    for bot in listing.get("bots") or []:
        if not isinstance(bot, dict) or not (
            bot.get("id") == selector or bot.get("name") == selector
        ):
            continue
        server = bot.get("server")
        host = server.get("on") if isinstance(server, dict) else None
        if (
            isinstance(host, str)
            and remote_ssh.ALIAS.fullmatch(host)
            and host not in ("local", "bot")
        ):
            bot_id = bot.get("id")
            found.add((host, bot_id if isinstance(bot_id, str) and bot_id else None))
    return sorted(found, key=lambda item: (item[0], item[1] or ""))


def _ambiguous(shown: str, selector: str, matches: list[dict]) -> Stop:
    hint = prompt_record.ambiguous_hint(matches)
    return die(
        f"--managed-by {shown}: multiple Orca bots match {selector!r}, pass bot:<id> instead{hint}"
    )


def _canonical(address: str, bot: dict, shown: str) -> str:
    """Keep canonical addresses as given; resolve display names with spaces/signs to bot:<id>."""
    if prompt_record.BOT.fullmatch(address):
        return address
    bot_id = bot.get("id")
    if isinstance(bot_id, str) and prompt_record.BOT.fullmatch(f"bot:{bot_id}"):
        return f"bot:{bot_id}"
    raise die(f"--managed-by {shown}: Orca bot has no valid id for display name {address!r}")


def _bot(address: str, environment: str | None = None) -> str:
    """A bot manager must be one unique Orca bot on that host, matched by exact id or display name.
    A bare selector this host lacks takes the one paired host that lists it, so a bot can manage
    the worker it launches on another host."""
    selector = address.removeprefix("bot:")
    shown = f"{environment}:{address}" if environment else address
    try:
        listing = _listing(environment)
        bots = _local(listing)
    except SlopmeisterError as error:
        raise die(f"--managed-by {shown}: Orca did not list its bots: {error}") from None
    matches = prompt_record.match_bots(bots, selector)
    if len(matches) == 1:
        return _canonical(address, matches[0], shown)
    if len(matches) > 1:
        raise _ambiguous(shown, selector, matches)
    if environment:
        raise die(
            f"--managed-by {shown}: no Orca bot named {selector} on paired Orca '{environment}'"
        )
    paired = _paired(listing, selector)
    hosts = sorted({host for host, _ in paired})
    if len(hosts) > 1:
        candidates = sorted(
            {
                f"{host}:bot:{bot_id}"
                for host, bot_id in paired
                if bot_id and prompt_record.BOT.fullmatch(f"bot:{bot_id}")
            }
        )
        hint = f" ({', '.join(candidates)})" if candidates else ""
        raise die(
            f"--managed-by {shown}: paired Orcas {', '.join(hosts)} each list a bot named "
            f"{selector}, name one as <environment>:{address}{hint}"
        )
    if not hosts:
        raise die(
            f"--managed-by {shown}: no Orca bot named {selector} on this host or a paired one"
        )
    # The paired host's own list confirms the bot, as an explicit route is confirmed.
    return f"{hosts[0]}:{_bot(address, hosts[0])}"


def live(route: str) -> bool:
    """Whether a saved manager route still names one unique bot on its host, checked as a launch
    checks it. An Orca failure proves nothing, so the redispatch stops instead of launching
    without it."""
    parsed = prompt_record.parse_route(route)
    if parsed is None:
        return False
    environment, address = parsed
    try:
        bots = _local(_listing(environment))
    except SlopmeisterError as error:
        raise die(f"Orca did not show saved manager route {route}: {error}; retry") from None
    return len(prompt_record.match_bots(bots, address.removeprefix("bot:"))) == 1
