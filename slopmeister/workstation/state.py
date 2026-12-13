"""One comparison of the home install against this machine, read by install, diff and drift."""

from dataclasses import dataclass
from functools import cache
import os
from pathlib import Path
import re
import subprocess

from slopmeister.paths import ROOT
from slopmeister.workstation import (
    agy_hooks,
    bot_reads,
    checkout,
    codex_config,
    codex_hooks,
    manifest,
    orca,
    rules,
)
from slopmeister.workstation.manifest import (
    APPLET,
    BOT_RECORD,
    BOTS,
    CODEX_CONFIG,
    VAULT_REPOSITORY,
    Entry,
)

UNCHANGED = "unchanged"
MISSING = "missing"
DIFFERS = "differs"
UNSAFE = "unsafe symlink"
# The exclude file lives inside the vault repository, which vault:init creates and fills.
BLOCKED = "waiting for the vault repository"
# A present profile a worker launch would refuse too. Install leaves that bot's readers alone,
# and diff, drift and doctor count it until the operator repairs or removes the profile.
INVALID = "profile invalid"
WAITING = "waiting for its Orca bot"
UNSAVED = "holds text its job file lacks"
PENDING = (MISSING, DIFFERS, UNSAFE, INVALID, UNSAVED, checkout.REFUSED)
SOUL = "SOUL.md"
# What Orca writes into a new bot. An edited heading or last line is the operator's own text.
STARTER = re.compile(
    rb"\A# (.+)\n+Describe \1 here: what it is for, how it talks, "
    rb"and what it must never do\.[ \t]*(?=\n|\Z)"
)
HISTORY_TIMEOUT = 30


@dataclass(frozen=True)
class Item:
    name: str
    status: str
    entry: Entry | None = None

    @property
    def pending(self) -> bool:
        return self.status in PENDING


def link_in(home: Path, name: str | Path) -> Path | None:
    """Check only managed components below the selected home, not its own ancestors."""
    path = home
    for part in Path(name).parts:
        path /= part
        if path.is_symlink():
            return path
    return None


def own_text(soul: bytes) -> bytes:
    """A SOUL.md without Orca's starter text, blank when nobody wrote in it."""
    return STARTER.sub(b"", soul).strip()


def _lines(text: bytes) -> list[bytes]:
    return [line.strip() for line in text.split(b"\n") if line.strip()]


@cache
def _committed(bot: str) -> frozenset[bytes]:
    """Every line a committed render of this bot ever held, so every line an install wrote.

    A merge can hold lines that neither side had, and `-m` shows those too. Empty when Git
    cannot say, which makes each line the operator's and keeps the file.
    """
    command = [
        "git",
        "-C",
        str(ROOT),
        "log",
        "-p",
        "-m",
        "-U0",
        "--text",
        "--no-color",
        "--no-ext-diff",
    ]
    command += ["--format=", "HEAD", "--", f"dist/orca/bots/{bot}/{SOUL}"]
    try:
        found = subprocess.run(command, capture_output=True, check=True, timeout=HISTORY_TIMEOUT)
    except OSError, subprocess.SubprocessError:
        return frozenset()
    added = (line[1:].strip() for line in found.stdout.split(b"\n") if line.startswith(b"+"))
    return frozenset(added)


def unsaved(name: str, soul: bytes, expected: bytes = b"") -> bool:
    """Does this bot have a line absent from the job and all previous renders?"""
    if not name.startswith(f"{BOTS}/") or Path(name).name != SOUL:
        return False
    current = set(_lines(expected))
    left = [line for line in _lines(own_text(soul)) if line not in current]
    committed = _committed(Path(name).parent.name) if left else frozenset()
    return any(line not in committed for line in left)


def without_job(home: Path) -> list[str]:
    """Each SOUL.md in an Orca bot that has its own text and no job file here."""
    found = []
    for record in sorted((home / BOTS).glob(f"*/{BOT_RECORD}")):
        soul, name = record.with_name(SOUL), f"{BOTS}/{record.parent.name}/{SOUL}"
        if link_in(home, name) or record.parent.name in manifest.BOT_NAMES or not soul.is_file():
            continue
        if unsaved(name, soul.read_bytes()):
            found.append(name)
    return found


def _skip(home: Path, name: str) -> str | None:
    if link_in(home, name):
        return UNSAFE
    if not name.startswith(f"{BOTS}/"):
        return None
    folder = name.removeprefix(f"{BOTS}/").split("/")[0]
    record = home / BOTS / folder / BOT_RECORD
    return WAITING if record.is_symlink() or not record.is_file() else None


def _status(entry: Entry, home: Path) -> str:
    if entry.needs_vault_repository and not (home / VAULT_REPOSITORY).is_dir():
        return BLOCKED
    destination = home / entry.destination
    if not destination.exists():
        return MISSING
    live = destination.read_bytes() if destination.is_file() else None
    expected = entry.expected(home)
    if unsaved(entry.destination, live or b"", expected):
        return UNSAVED
    runnable = entry.flag != manifest.EXEC or os.access(destination, os.X_OK)
    return UNCHANGED if live == expected and runnable else DIFFERS


def _bot_reads(home: Path, name: str) -> str:
    try:
        expected = bot_reads.expected(home, name)
    except ValueError:
        return INVALID
    trusted = bot_reads.folder_trusted(home, name)
    if not (home / name).exists():
        return MISSING if expected or not trusted else UNCHANGED
    same = bot_reads.live(home / name) == expected
    return UNCHANGED if same and trusted else DIFFERS


def items(home: Path, *, include_meter: bool = False) -> list[Item]:
    meter = include_meter or manifest.meter_configured(home)
    found = [
        Item(entry.destination, _skip(home, entry.destination) or _status(entry, home), entry)
        for entry in manifest.entries()
        if meter or entry.destination not in manifest.METER_ENTRIES
    ]
    found.insert(0, Item(checkout.NAME, checkout.status(home)))
    found.append(
        Item(
            codex_hooks.NAME,
            UNSAFE if link_in(home, codex_hooks.NAME) else codex_hooks.status(home),
        )
    )
    found.append(
        Item(agy_hooks.NAME, UNSAFE if link_in(home, agy_hooks.NAME) else agy_hooks.status(home))
    )
    found.append(
        Item(CODEX_CONFIG, UNSAFE if link_in(home, CODEX_CONFIG) else codex_config.status(home))
    )
    found.extend(
        Item(name, UNSAFE if link_in(home, name) else rules.status(home, name))
        for name in rules.NAMES
    )
    found.extend(
        Item(name, _skip(home, name) or _bot_reads(home, name)) for name in bot_reads.names()
    )
    if manifest.mac_only():
        found.append(Item(orca.NAME, UNSAFE if link_in(home, orca.NAME) else orca.status(home)))
        if link_in(home, APPLET):
            applet = UNSAFE
        else:
            applet = UNCHANGED if (home / APPLET).exists() else MISSING
        found.append(Item(APPLET, applet))
    return found


def skipped(item: Item) -> str | None:
    """Report entries that cannot be installed or are already unchanged."""
    if item.status == BLOCKED:
        return f"  no vault repository yet, run task vault:init first, skipping: {item.name}"
    if item.status == WAITING:
        return f"  no Orca bot yet, create it in Orca first, skipping: {item.name}"
    if item.status == UNSAFE:
        return f"  {UNSAFE}: {item.name}, resolve the link before installing"
    show = item.status in (INVALID, checkout.REFUSED) or not item.pending
    return f"  {item.status}: {item.name}" if show else None


def pending(home: Path) -> list[Item]:
    return [item for item in items(home) if item.pending]
