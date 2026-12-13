"""`slopmeister workstation doctor|diff|drift|install|clean|glab-login`, this machine's setup."""

import argparse
from collections.abc import Sequence
from dataclasses import asdict
import difflib
import json
from pathlib import Path

from slopmeister.errors import EXIT_USAGE
from slopmeister.workstation import (
    agy_hooks,
    bot_reads,
    checkout,
    clean,
    codex_config,
    codex_hooks,
    doctor,
    drift,
    glab_login,
    install,
    manifest,
    op_setup,
    orca,
    rules,
    state,
)

# A Claude settings file may hold a key in its env section.
WITHHELD = {f"{manifest.BOTS}/{name}/.claude/settings.json" for name in manifest.BOT_NAMES}


def _change(item: state.Item, home: Path) -> str:
    if item.name in rules.NAMES or item.name in bot_reads.names():
        return (rules if item.name in rules.NAMES else bot_reads).change(home, item.name)
    merged = {
        checkout.NAME: checkout.change,
        manifest.CODEX_CONFIG: codex_config.change,
        codex_hooks.NAME: codex_hooks.change,
        agy_hooks.NAME: agy_hooks.change,
        orca.NAME: orca.change,
    }
    if item.name in merged:
        return merged[item.name](home)
    if item.entry is None:
        return f"  would build: {item.name} (osacompile)"
    live = home / item.name
    if live.is_file():
        expected = item.entry.expected(home).decode(errors="replace").splitlines(keepends=True)
        current = live.read_text(errors="replace").splitlines(keepends=True)
        if item.name in WITHHELD:
            body = (
                f"  differs: {len(current)} live lines, {len(expected)} in {item.entry.source}, "
                "live lines withheld because the file may hold a key"
            )
        else:
            lines = difflib.unified_diff(current, expected, f"~/{item.name}", item.entry.source)
            body = "".join(lines).rstrip("\n") or "  differs: the execute bit is missing"
        if item.status == state.UNSAVED:
            body = f"  {item.status}, install keeps it, see {install.SAVE_TEXT}\n" + body
        output = f"--- {item.name} ---\n" + body
    else:
        output = f"--- {item.name} ---\n  (new file)"
    return output


def _diff(home: Path) -> int:
    """Show what install would change against the live files, write nothing."""
    for name in state.without_job(home):
        print(f"  no job file: {name} holds its own text, see {install.SAVE_TEXT}")
    pending = state.pending(home)
    for item in state.items(home):
        print(state.skipped(item) or _change(item, home))
    print(f"\n{len(pending)} file(s) differ. Nothing written.")
    return 0


def _install(home: Path, names: list[str], everything: bool) -> int:
    if not names and not everything:
        pending = {item.name for item in state.pending(home)}
        print("name groups or entries to install, or pass --all:")
        for group, members in manifest.groups().items():
            count = sum(1 for member in members if member in pending)
            print(f"  {group}: {count} pending ({len(members)} total)")
        print("example: task home:install -- core policy  (run task home:diff for file details)")
        return EXIT_USAGE
    chosen = set(manifest.names()) - manifest.METER_ENTRIES if everything else install.select(names)
    install.install(home, chosen)
    return 0


def _parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(prog="slopmeister workstation")
    commands = parser.add_subparsers(dest="command", required=True)
    report = commands.add_parser("doctor", help="one JSON result per requirement, write nothing")
    report.add_argument("--vault")
    commands.add_parser("diff", help="show what install would change, write nothing")
    commands.add_parser("drift", help="home notices in linked worktrees, exit 1 on other drift")
    setup = commands.add_parser("install", help="write the named entries, backups kept")
    setup.add_argument("names", nargs="*")
    setup.add_argument("--all", action="store_true", dest="everything")
    leftovers = commands.add_parser("clean", help="list agent leftovers, remove with --apply")
    leftovers.add_argument("--apply", action="store_true")
    commands.add_parser("glab-login", help="sign glab in from the environment op run fills")
    tokens = commands.add_parser("op-setup", help="install the session op's tokens or its route")
    tokens.add_argument("part", choices=("tokens", "approval"))
    commands.add_parser("orca-forget", help="forget removed worktrees Orca still shows")
    return parser


def _doctor(home: Path, args: argparse.Namespace) -> int:
    print(json.dumps([asdict(found) for found in doctor.doctor(home, args.vault)], indent=1))
    return 0


COMMANDS = {
    "doctor": _doctor,
    "diff": lambda home, args: _diff(home),
    "drift": lambda home, args: drift.drift(home),
    "install": lambda home, args: _install(home, args.names, args.everything),
    "clean": lambda home, args: clean.clean(args.apply),
    "glab-login": lambda home, args: glab_login.login(),
    "op-setup": lambda home, args: op_setup.setup(args.part),
    "orca-forget": lambda home, args: orca.forget_stale(home),
}


def main(argv: Sequence[str]) -> int:
    args = _parser().parse_args(argv)
    return COMMANDS[args.command](Path.home(), args)
