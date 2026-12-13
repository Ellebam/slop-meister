"""Write the named home entries, backing up every file it replaces."""

from collections.abc import Iterable
from datetime import datetime
import json
import os
from pathlib import Path
import secrets
import shutil
import stat
import subprocess

from slopmeister import paths
from slopmeister.errors import SlopmeisterError, UsageError
from slopmeister.session import codex_plugin_hooks, codex_plugin_sync
from slopmeister.session.launch_identity import replace_bytes
from slopmeister.workstation import (
    agy_hooks,
    bot_reads,
    checkout,
    codex_config,
    codex_hooks,
    manifest,
    orca,
    rules,
    state,
)
from slopmeister.workstation.manifest import APPLET, CODEX_CONFIG, EXEC, RELOAD, Entry

BACKUP_ROOT = ".slopmeister-backup"
STOPPED = {"darwin": "launchd job(s) not running", "linux": "systemd unit(s) not set up"}
SERVICE_TIMEOUT = 30
APPLET_TIMEOUT = 120


SAVE_TEXT = "src/skills/workstation/plots-and-bots.md#save-a-change-in-a-bot"


class UnsavedText(SlopmeisterError):
    """A bot's SOUL.md holds text that replacing it would remove."""


def _run(
    command: list[str], *, seconds: int = SERVICE_TIMEOUT, capture: bool = False
) -> subprocess.CompletedProcess:
    try:
        return subprocess.run(command, capture_output=capture, check=False, timeout=seconds)
    except subprocess.TimeoutExpired as error:
        raise SlopmeisterError(f"{Path(command[0]).name} install step timed out") from error


def backup_dir(home: Path) -> Path:
    return home / BACKUP_ROOT / datetime.now().strftime("%Y%m%d-%H%M%S-%f")


def select(names: Iterable[str]) -> set[str]:
    chosen, known = set(names), set(manifest.names())
    unknown = sorted(chosen - known)
    if unknown:
        raise UsageError(
            f"unknown entries {', '.join(unknown)}, choose from {', '.join(sorted(known))}"
        )
    return chosen


def _systemd(unit: str) -> bool:
    """Lingering starts the unit at boot without a login, see docs/phone-access.md."""
    steps = (
        ["systemctl", "--user", "daemon-reload"],
        ["systemctl", "--user", "enable", unit],
        ["systemctl", "--user", "restart", unit],
        ["loginctl", "enable-linger"],
    )
    for step in steps:
        if _run(step).returncode != 0:
            print(f"  NOT set up, this step failed: {' '.join(step)}")
            return False
    print("  systemd unit enabled and restarted, lingering on")
    return True


def _reload(destination: Path, label: str) -> bool:
    """A failed bootstrap leaves the job stopped, so it is named, never counted as installed."""
    if paths.platform() == "linux":
        return _systemd(destination.name)
    domain = f"gui/{os.getuid()}"
    _run(["launchctl", "bootout", f"{domain}/{label}"], capture=True)
    if _run(["launchctl", "bootstrap", domain, str(destination)]).returncode == 0:
        print("  launchd job reloaded")
        return True
    print(f"  NOT running, load it with: launchctl bootstrap {domain} {destination}")
    return False


def _refuse_unsaved(name: str, live: bytes | None, expected: bytes) -> None:
    if not state.unsaved(name, live or b"", expected):
        return
    job = f"plots/home/orca/bots/{Path(name).parent.name}.md"
    raise UnsavedText(f"  kept: {name}, save your edits in {job}, render and install again.")


def _publish(entry: Entry, destination: Path, expected: bytes) -> None:
    """Stage the new file first, so a line the operator saves meanwhile still stops the install."""
    if destination.name != state.SOUL:
        replace_bytes(destination, expected, 0o755 if entry.flag == EXEC else None)
        return
    staged = destination.with_name(f".{destination.name}.{secrets.token_hex(8)}.new")
    mode = stat.S_IMODE(destination.stat().st_mode) if destination.exists() else None
    try:
        replace_bytes(staged, expected, mode)
        _refuse_unsaved(entry.destination, rules._read(destination), expected)
        staged.replace(destination)
    finally:
        staged.unlink(missing_ok=True)


def _write(entry: Entry, home: Path, backups: Path) -> str:
    """Returns the label of a launchd job that did not come back, empty when all is well."""
    destination = home / entry.destination
    if destination.is_symlink():
        raise SlopmeisterError(f"symlink refused: {entry.destination}")
    original = rules._read(destination)
    if original is not None:
        rules._backup(backups, entry.destination, original)
    destination.parent.mkdir(parents=True, exist_ok=True)
    _publish(entry, destination, entry.expected(home))
    if entry.flag == RELOAD and not _reload(destination, destination.stem):
        return destination.stem
    return ""


def _applet(home: Path) -> bool:
    if shutil.which("osacompile") is None:
        print(f"  osacompile not found, skipping: {APPLET}")
        return False
    target = home / APPLET
    target.parent.mkdir(parents=True, exist_ok=True)
    command = ["osacompile", "-o", str(target), "-e", manifest.APPLET_SCRIPT]
    try:
        result = _run(command, seconds=APPLET_TIMEOUT)
    except SlopmeisterError:
        shutil.rmtree(target, ignore_errors=True)
        raise
    if result.returncode != 0:
        shutil.rmtree(target, ignore_errors=True)
        print("  osacompile failed, build it by hand, see docs/vault-history-macos.md")
        return False
    print(f"  built: {APPLET}")
    print("  first run blocks on a consent dialog, allow it once")
    return True


def _orca(home: Path, backups: Path) -> bool:
    sent = orca.install(home, backups)
    if sent:
        print(f"  installed: {orca.NAME}")
    for line in orca.by_hand(home):
        print(line)
    return sent


def _apply(item: state.Item, home: Path, backups: Path) -> tuple[int, str]:
    if item.status == state.UNSAFE:
        raise SlopmeisterError(f"symlink refused: {item.name}")
    line = state.skipped(item)
    if line:
        print(line)
        return 0, ""
    merged = {
        checkout.NAME: checkout.install,
        CODEX_CONFIG: codex_config.install,
        codex_hooks.NAME: codex_hooks.install,
        agy_hooks.NAME: agy_hooks.install,
    }
    if item.name in rules.NAMES or item.name in bot_reads.names() or item.name in merged:
        if item.name in rules.NAMES:
            rules.install(home, backups, item.name)
        elif item.name in bot_reads.names():
            bot_reads.install(home, backups, item.name)
        else:
            merged[item.name](home, backups)
        print(f"  installed: {item.name}")
        return 1, ""
    if item.entry is None:
        return int(_orca(home, backups) if item.name == orca.NAME else _applet(home)), ""
    stopped = _write(item.entry, home, backups)
    print(f"  installed: {item.name}")
    return 1, stopped


def _preflight(home: Path, items: list[state.Item], backups: Path) -> None:
    for item in items:
        if item.status == checkout.REFUSED:
            raise SlopmeisterError(f"{item.status}: {item.name}")
        # Only the managed checkout link itself may be a symlink.
        name = Path(item.name).parent if item.name == checkout.NAME else item.name
        link = state.link_in(home, name)
        if not link and item.pending and (home / item.name).is_file():
            link = state.link_in(home, (backups / item.name).relative_to(home))
        if link:
            raise SlopmeisterError(
                f"unsafe symlink: {link}. Resolve the link before retrying. Nothing written."
            )


def _install_items(
    items: list[state.Item], home: Path, backups: Path
) -> tuple[int, list[str], list[str]]:
    installed, stopped, kept = [], [], []
    try:
        for item in items:
            try:
                count, label = _apply(item, home, backups)
            except UnsavedText as error:
                print(error)
                kept.append(Path(item.name).parent.name)
                continue
            if count:
                installed.append(item.name)
            if label:
                stopped.append(label)
    except (OSError, ValueError, SlopmeisterError) as error:
        if installed:
            print("Installed before failure: " + ", ".join(installed))
        raise SlopmeisterError(f"cannot install {item.name}: {error}") from error
    return len(installed), stopped, kept


def _report(stopped: list[str], kept: list[str]) -> None:
    problems = [f"{STOPPED[paths.platform()]}: {', '.join(stopped)}"] if stopped else []
    if kept:
        problems.append(f"bot text not saved yet: {', '.join(kept)}, see {SAVE_TEXT}")
    if problems:
        raise SlopmeisterError("; ".join(problems))


def _validate(
    home: Path, items: list[state.Item], available: list[state.Item], chosen: set[str]
) -> None:
    """Refuse a pending entry whose existing file or runtime would break, before any write."""
    if any(item.name == orca.NAME and item.pending for item in items):
        orca.validate(home)
    rules.validate(home, {item.name for item in items if item.name in rules.NAMES and item.pending})
    # The Codex config's hook trust entry is computed from the hooks file, so either needs it.
    if any(item.name in (codex_hooks.NAME, CODEX_CONFIG) and item.pending for item in items):
        codex_hooks.validate(home)
    if codex_hooks.NAME in chosen:
        missing = [
            item.name
            for item in available
            if item.name in manifest.HOOK_RUNTIME and item.pending and item.name not in chosen
        ]
        if missing:
            raise UsageError("also select the Codex hook runtime: " + " ".join(missing))
    if any(item.name == agy_hooks.NAME and item.pending for item in items):
        agy_hooks.validate(home)


def _sync_codex_plugin_hooks(home: Path, chosen: set[str]) -> None:
    if chosen & {CODEX_CONFIG, codex_hooks.NAME}:
        approved, clean = codex_plugin_sync.sync_home(home)
        for line in approved:
            print(line)
        if not clean:
            row = codex_plugin_hooks.check(home)
            if row.status == "problem":
                print(json.dumps(row._asdict()))


def install(home: Path, chosen: set[str]) -> int:
    """Install the chosen pending entries. Returns the number written."""
    if not checkout.usable(home / checkout.NAME):
        chosen = chosen | {checkout.NAME}
    available = state.items(home, include_meter=bool(chosen & manifest.METER_ENTRIES))
    items = [item for item in available if item.name in chosen]
    backups = backup_dir(home)
    _preflight(home, items, backups)
    _validate(home, items, available, chosen)
    written, stopped, kept = _install_items(items, home, backups)
    changed = {item.name for item in items if item.pending} & manifest.METER_ENTRIES
    service = f".config/systemd/user/{manifest.HOST_METER_UNIT}.service"
    if changed == {service} and _run(["systemctl", "--user", "daemon-reload"]).returncode:
        stopped.append(service)
    print()
    if written:
        print(f"Installed {written} file(s). Backups in {backups}")
    elif any(item.pending for item in items):
        print("Nothing installed.")
    else:
        print("Everything already up to date.")
    if APPLET in chosen and not (home / APPLET).exists():
        print(
            "The VaultCommit applet is still absent, the launchd job cannot reach the vault "
            "without it, build it by hand per docs/vault-history-macos.md."
        )
    _sync_codex_plugin_hooks(home, chosen)
    _report(stopped, kept)
    return written
