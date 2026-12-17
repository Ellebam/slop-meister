"""Refuse an agy shell command that a command deny of agy's global settings or of the session names.

agy 1.5 applies none of the permission lists in its settings, so the home `PreToolUse` hook runs
this module before each `run_command`. It reads the hook event on stdin and the deny list from
`~/.gemini/antigravity-cli/settings.json`, which the home install writes from the render. A launched
worker adds its plot's Git denies in `SLOPMEISTER_AGY_DENY`, a JSON list the hook inherits from the
agy process. A value it cannot read or that holds anything but `command(...)` rules is denied. It
uses the shared shell command scanner in `memory_guard` (checking pipes, lists, subshells,
substitutions and `sh -c` at any quoting depth) and delegates shell `apply_patch` private-memory
checks to `memory_guard.memory_patch_denied`. An event or settings file it cannot read is denied,
and the `slopmeister-prompt` launcher prints a deny when this module fails. agy has no role rules,
so the render denies terminal input for every session. Only a bot, whose agent folder from the
event's `cwd` is an existing folder below `~/.orca/bots`, may run the `terminal_input` prefixes
(Orca `terminal send`/`close`). A folder it cannot resolve keeps
the denies.
"""

import fnmatch
import json
import os
from pathlib import Path
import re
import sys

from slopmeister.session import memory_guard
from slopmeister.session.memory_guard import SHELLS, _read

__all__ = ["BOTS", "REASON", "SESSION", "SETTINGS", "SHELLS", "TERMINAL_INPUT", "_read", "decision"]

SETTINGS = ".gemini/antigravity-cli/settings.json"
SESSION = "SLOPMEISTER_AGY_DENY"
REASON = "Slopmeister's deny list refuses {}, see the global instructions."
BOTS = ".orca/bots"
# The contract's terminal_input prefixes lifted inside verified Orca bot homes (`~/.orca/bots/*`).
TERMINAL_INPUT = (
    *(
        f"{orca} terminal {action}"
        for orca in ("/usr/bin/orca-ide", "/Applications/Orca.app/Contents/Resources/bin/orca")
        for action in ("send", "close")
    ),
)


def _matches(rule: str, command: str) -> bool:
    """agy's rule syntax: `regex:` from the start, a glob or a prefix of whole words."""
    if rule.startswith("regex:"):
        return re.match(rule.removeprefix("regex:"), command) is not None
    if "*" in rule:
        return fnmatch.fnmatchcase(command, rule)
    return command == rule or command.startswith(rule + " ")


def _commands(deny: object) -> list[str]:
    if not isinstance(deny, list) or any(not isinstance(rule, str) for rule in deny):
        raise ValueError("invalid deny list")
    return [r[len("command(") : -1] for r in deny if r.startswith("command(") and r.endswith(")")]


def _rules(home: str, session: str | None) -> list[str]:
    settings = json.loads(Path(home, SETTINGS).read_bytes())
    rules = _commands(settings["permissions"]["deny"])
    if session is None:
        return rules
    # The launcher writes only command rules, so any other entry means the list is not its own.
    listed = json.loads(session)
    extra = _commands(listed)
    if len(extra) != len(listed):
        raise ValueError("invalid session deny list")
    return rules + extra


def _in_bot_home(event: dict, home: str) -> bool:
    """The agent folder, not the hook's own, which agy sets to the folder of `hooks.json`."""
    cwd = event.get("cwd")
    if not isinstance(cwd, str) or not os.path.isabs(cwd):
        return False
    try:
        folder = Path(cwd).resolve(strict=True)
        bots = Path(home, BOTS).resolve(strict=True)
    except OSError:
        return False
    return folder.is_dir() and folder != bots and folder.is_relative_to(bots)


def _refusal(commands: list[str], rules: list[str]) -> str | None:
    if any(cmd and memory_guard.defaults_global_target(cmd) for cmd in commands):
        return memory_guard.DEFAULTS_REASON
    for command in commands:
        for rule in rules:
            if command and _matches(rule, command):
                return REASON.format(f"command({rule})")
    return None


def decision(event: object, home: str, session: str | None = None) -> dict[str, str]:
    try:
        if not isinstance(event, dict):
            raise TypeError("no event")
        line = event["toolCall"]["args"]["CommandLine"]
        rules = _rules(home, session)
        if _in_bot_home(event, home):
            rules = [rule for rule in rules if rule not in TERMINAL_INPUT]
        if not isinstance(line, str):
            raise TypeError("no command line")
        commands = _read(line)
    # A line nested deeper than Python's recursion limit is denied, not read in part.
    except (OSError, ValueError, TypeError, KeyError, RecursionError) as error:
        return {"decision": "deny", "reason": f"The Slopmeister guard cannot check this: {error!r}"}
    if (reason := _refusal(commands, rules)) is not None:
        return {"decision": "deny", "reason": reason}
    if memory_guard.memory_patch_denied(line, event.get("cwd"), home):
        return {"decision": "deny", "reason": memory_guard.REASON}
    return {"decision": "allow"}


def main() -> None:
    home = os.environ.get("HOME", "")
    try:
        event = json.load(sys.stdin)
    except ValueError:
        event = None
    session = os.environ.get(SESSION)
    answer = decision(event, home, session) if os.path.isabs(home) else {"decision": "deny"}
    print(json.dumps(answer))


if __name__ == "__main__":
    main()
