"""One comparison of the home install against this machine, read by install, diff and drift."""

from dataclasses import dataclass
import os
from pathlib import Path

from slopmeister.workstation import (
    agy_hooks,
    bot_reads,
    codex_config,
    codex_hooks,
    manifest,
    orca,
    rules,
)
from slopmeister.workstation.manifest import APPLET, CODEX_CONFIG, VAULT_REPOSITORY, Entry

UNCHANGED = "unchanged"
MISSING = "missing"
DIFFERS = "differs"
UNSAFE = "unsafe symlink"
# The exclude file lives inside the vault repository, which vault:init creates and fills.
BLOCKED = "waiting for the vault repository"
# A present profile a worker launch would refuse too. Install leaves that bot's readers alone,
# and diff, drift and doctor count it until the operator repairs or removes the profile.
INVALID = "profile invalid"
PENDING = (MISSING, DIFFERS, UNSAFE, INVALID)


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


def _status(entry: Entry, home: Path) -> str:
    if link_in(home, entry.destination):
        return UNSAFE
    if entry.needs_vault_repository and not (home / VAULT_REPOSITORY).is_dir():
        return BLOCKED
    destination = home / entry.destination
    if not destination.exists():
        return MISSING
    same = destination.is_file() and destination.read_bytes() == entry.expected(home)
    runnable = entry.flag != manifest.EXEC or os.access(destination, os.X_OK)
    return UNCHANGED if same and runnable else DIFFERS


def _bot_reads(home: Path, name: str) -> str:
    if link_in(home, name):
        return UNSAFE
    try:
        expected = bot_reads.expected(home, name)
    except ValueError:
        return INVALID
    trusted = bot_reads.folder_trusted(home, name)
    if not (home / name).exists():
        return MISSING if expected or not trusted else UNCHANGED
    same = bot_reads.live(home / name) == expected
    return UNCHANGED if same and trusted else DIFFERS


def items(home: Path) -> list[Item]:
    found = [Item(entry.destination, _status(entry, home), entry) for entry in manifest.entries()]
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
    found.extend(Item(name, _bot_reads(home, name)) for name in bot_reads.names())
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
    if item.status == UNSAFE:
        return f"  {UNSAFE}: {item.name}, resolve the link before installing"
    if item.status == INVALID:
        return f"  {INVALID}: {item.name}"
    return None if item.pending else f"  unchanged: {item.name}"


def pending(home: Path) -> list[Item]:
    return [item for item in items(home) if item.pending]
