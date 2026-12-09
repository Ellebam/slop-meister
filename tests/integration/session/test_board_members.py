"""The board role deploys the package's top-level files as they are, so they must stand alone."""

import ast
from pathlib import Path
import sys

ROOT = Path(__file__).resolve().parents[3]
PACKAGE = ROOT / "slopmeister/session/decision_board"


def imported(path: Path) -> list[str]:
    """The absolute module names one file imports."""
    names = []
    for node in ast.walk(ast.parse(path.read_text())):
        if isinstance(node, ast.Import):
            names += [alias.name for alias in node.names]
        elif isinstance(node, ast.ImportFrom) and not node.level:
            names.append(node.module or "")
    return names


def test_board_package_imports_only_the_standard_library_and_itself():
    """Bug: an import from outside the package or a subpackage breaks the deployed board."""
    assert not [path for path in PACKAGE.rglob("*.py") if path.parent != PACKAGE]
    foreign = [
        f"{path.name}: {name}"
        for path in sorted(PACKAGE.glob("*.py"))
        for name in imported(path)
        if name.split(".")[0] not in sys.stdlib_module_names
    ]
    assert not foreign, f"the deployed board cannot import {foreign}"
