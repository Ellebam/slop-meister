"""Writing rules for the plot sources, the global source's length and fixed checkout folders."""

from collections.abc import Iterable
from fnmatch import fnmatch
from pathlib import Path
import re

from slopmeister.quality.inventory import IGNORED

GLOBAL = "plots/home/global.md"
GLOBAL_MAX_LINES = 200
# Skill bodies and the home tool trees follow their own formats, see docs/plot-shape.md.
# As with find, a star crosses directories.
EXCLUDED = ("plots/*/skills/*", "plots/home/claude/*", "plots/home/codex/*")
CODE_SPAN = re.compile(r"`[^`]*`")
AT_TOKEN = re.compile(r"(^|\s)@\S")
# The checkout may live in any folder, so only the link in a hidden home folder may be named.
# The arms are a path from a home folder, the same in quotes, where a folder name may hold a
# space, and the usual folder without a home.
HOME = r"""(?:~|\$HOME|\$\{HOME\}|%h|<home>|(?<![\w.-])/(?:Users|home)/[^/\s"'`]+)"""
FOLDER = r"slop-?meister(?![\w-]|\.\w)"
FIXED_CHECKOUT = re.compile(
    rf"{HOME}/(?!\.)(?:[\w.<>-]+/)*{FOLDER}"
    rf"|[\"']{HOME}/(?!\.)(?:[\w.<> -]+/)*{FOLDER}"
    rf"|(?<![\w-])dev/{FOLDER}"
)
# README.md shows an example folder. A launched session's own root files
# name its real checkout, so only the sources are read.
CHECKOUT_SOURCES = re.compile(r"(?:bin|docs|plots|slopmeister|src|taskfiles)/|Taskfile\.yml$")


def _plot_sources(root: Path) -> list[Path]:
    plots = root / "plots"
    return sorted(
        path
        for path in plots.rglob("*.md")
        if not any(fnmatch(str(path.relative_to(root)), pattern) for pattern in EXCLUDED)
    )


def _punctuation(line: str) -> bool:
    return ("—" in line or ";" in line) and "`" not in line


def _fixed_checkouts(root: Path, paths: Iterable[str]) -> list[str]:
    found = []
    for relative in paths:
        path = root / relative
        compiled = any(fnmatch(relative, pattern) for pattern in IGNORED)
        if compiled or not CHECKOUT_SOURCES.match(relative) or not path.is_file():
            continue
        for number, line in enumerate(path.read_text(errors="replace").splitlines(), 1):
            if FIXED_CHECKOUT.search(line):
                found.append(
                    f"{relative}:{number} names a fixed checkout folder, "
                    "use ~/.slopmeister/checkout"
                )
    return found


def findings(root: Path, paths: Iterable[str] = ()) -> list[str]:
    found = _fixed_checkouts(root, paths)
    source = root / GLOBAL
    if source.exists():
        lines = len(source.read_text().splitlines())
        if lines > GLOBAL_MAX_LINES:
            found.append(f"{GLOBAL} is {lines} lines, keep it under {GLOBAL_MAX_LINES}")
    for path in _plot_sources(root):
        relative = path.relative_to(root)
        text = path.read_text().splitlines()
        if any(_punctuation(line) for line in text):
            found.append(f"{relative} carries an em dash or a mid-sentence semicolon outside code")
        if any(AT_TOKEN.search(CODE_SPAN.sub("", line)) for line in text):
            found.append(
                f"{relative} carries an @token outside backticks, "
                "Claude Code would treat it as an import"
            )
    return found
