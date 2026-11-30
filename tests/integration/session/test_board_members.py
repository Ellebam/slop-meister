"""The board's host runs a snapshot of named files, so the board's imports are a pinned list."""

import ast
from pathlib import Path
import re

ROOT = Path(__file__).resolve().parents[3]
ENTRY = "slopmeister.session.board"


def source(module: str) -> Path | None:
    path = ROOT / module.replace(".", "/")
    if path.with_suffix(".py").is_file():
        return path.with_suffix(".py")
    return path / "__init__.py" if (path / "__init__.py").is_file() else None


def imported(path: Path) -> set[str]:
    """Each `slopmeister` module one file imports, also inside a function."""
    package = path.relative_to(ROOT).parts[:-1]
    names = set()
    for node in ast.walk(ast.parse(path.read_text())):
        if isinstance(node, ast.Import):
            names |= {alias.name for alias in node.names}
        elif isinstance(node, ast.ImportFrom):
            above = package[: len(package) - node.level + 1] if node.level else ()
            base = ".".join(filter(None, [*above, node.module]))
            names |= {f"{base}.{alias.name}" for alias in node.names} | {base}
    return {name for name in names if name.split(".")[0] == "slopmeister"}


def members() -> set[str]:
    """Every file Python reads to import the board entry, package files included."""
    found: set[Path] = set()
    waiting = [ENTRY]
    while waiting:
        module = waiting.pop()
        path = source(module)
        if path is None or path in found:
            continue
        found.add(path)
        waiting += [*imported(path), module.rpartition(".")[0]]
    return {str(path.relative_to(ROOT)) for path in found}


def test_board_archive_lists_exactly_the_files_the_board_imports():
    """Bug: the board host's snapshot is a fixed list, so an unlisted import breaks the board."""
    tasks = (ROOT / "taskfiles/host.yml").read_text()
    block = tasks.split("BOARD_ARCHIVE_PATHS: >-", 1)[1].split("\n\n", 1)[0]
    listed = set(re.findall(r"slopmeister/[\w/]+\.py", block))
    assert members() == listed, (
        "BOARD_ARCHIVE_PATHS in taskfiles/host.yml must list the board's files. "
        f"Imported but not listed: {sorted(members() - listed)}. "
        f"Listed but not imported: {sorted(listed - members())}."
    )
