"""Add Slopmeister's guard hook to agy's global hooks file, every other named hook unchanged.

agy 1.5 applies no permission list from its settings, so this `PreToolUse` hook refuses the
command denies, see slopmeister/session/agy_guard.py. Orca writes its own named hook to the same
file, so the install sets only the `slopmeister-guard` entry.
"""

import json
from pathlib import Path

from slopmeister.agy.rules import GUARD, HOOK
from slopmeister.errors import SlopmeisterError
from slopmeister.workstation import rules

NAME = ".gemini/config/hooks.json"


def _parsed(home: Path) -> tuple[bytes | None, dict]:
    try:
        original = rules._read(home / NAME)
        hooks = json.loads(original) if original is not None else {}
    except OSError, ValueError:
        raise SlopmeisterError(f"unreadable, unsafe or invalid {NAME}, nothing written") from None
    if not isinstance(hooks, dict) or any(not isinstance(group, dict) for group in hooks.values()):
        raise SlopmeisterError(f"unsupported {NAME} shape, nothing written")
    return original, {**hooks, HOOK: GUARD}


def status(home: Path) -> str:
    try:
        original, updated = _parsed(home)
    except SlopmeisterError:
        return "differs"
    if original is None:
        return "missing"
    return "unchanged" if json.loads(original) == updated else "differs"


def change(home: Path) -> str:
    try:
        _parsed(home)
    except SlopmeisterError:
        return f"  unreadable: {NAME}, compared nothing"
    return f"  {status(home)}: {NAME} `{HOOK}` PreToolUse guard"


def validate(home: Path) -> None:
    """Refuse before the first write of an install, so a bad file stops every item."""
    _parsed(home)


def install(home: Path, backups: Path) -> None:
    rules.replace_json(home, backups, NAME, *_parsed(home))
