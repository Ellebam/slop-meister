"""Import direction, cycles, the self-contained session subpackage and runtime edges."""

import ast
from dataclasses import dataclass, field
from importlib.util import resolve_name
from pathlib import Path
import re
import sys

from slopmeister.errors import SlopmeisterError
from slopmeister.quality.budgets import Violation, block_children

PACKAGE = "slopmeister"
SESSION = "slopmeister.session"
VAULT_RUNTIME = "slopmeister.vault.runtime"
FORBIDDEN_TARGETS = {"tests", "scripts"}
RUNTIME_EDGE = re.compile(
    r"scripts/[\w./-]+\.py|runpy\.run_(?:path|module)|sys\.path\.(?:insert|append)"
)
# The gate runner's catalogue launches every check as a command, that is its job, not reuse.
EDGE_EXEMPT = ("slopmeister/check/catalogue.py",)


def module_name(relative: str) -> str:
    parts = Path(relative).with_suffix("").parts
    if parts[-1] == "__init__":
        parts = parts[:-1]
    return ".".join(parts)


def _resolve_import_from(node: ast.ImportFrom, module: str, package: str) -> str:
    target = "." * node.level + (node.module or "")
    try:
        return resolve_name(target, package)
    except ImportError as error:
        raise SlopmeisterError(f"{module}:{node.lineno}: {error}") from None


def imported_names(tree: ast.Module, module: str, is_package: bool) -> list[tuple[str, str | None]]:
    """Every import as (module, imported name), the name being None for a plain import."""
    names: list[tuple[str, str | None]] = []
    package = module if is_package else module.rpartition(".")[0]
    stack: list[ast.AST] = list(reversed(tree.body))
    while stack:
        node = stack.pop()
        if isinstance(node, ast.Import):
            names.extend((alias.name, None) for alias in node.names)
            continue
        if isinstance(node, ast.ImportFrom):
            target = _resolve_import_from(node, module, package)
            names.extend((target, alias.name) for alias in node.names)
            continue
        if children := block_children(node):
            stack.extend(reversed(children))
    return names


def _resolve(name: str, known: set[str]) -> str | None:
    """The longest known module prefix of an imported name, or None for stdlib and third party."""
    parts = name.split(".")
    for end in range(len(parts), 0, -1):
        candidate = ".".join(parts[:end])
        if candidate in known:
            return candidate
    return None


def graph_from_imports(
    extracted: dict[str, tuple[list[tuple[str, str | None]], bool]],
) -> dict[str, list[str]]:
    """Build the module dependency graph from already-extracted module imports."""
    known = set(extracted)
    edges: dict[str, list[str]] = {}
    for module, (names, _) in extracted.items():
        targets = set()
        for module_part, name in names:
            full = f"{module_part}.{name}" if name else module_part
            internal = f"{SESSION}.{module_part.split('.')[0]}"
            if (module == SESSION or module.startswith(SESSION + ".")) and extracted.get(
                internal, ([], False)
            )[1]:
                full, module_part = f"{SESSION}.{full}", f"{SESSION}.{module_part}"
            targets.add(_resolve(full, known) or module_part)
        edges[module] = sorted(targets)
    return edges


@dataclass
class Walk:
    edges: dict[str, list[str]]
    stack: list[str] = field(default_factory=list)
    seen: set[str] = field(default_factory=set)
    cycles: list[list[str]] = field(default_factory=list)


def _visit(node: str, walk: Walk) -> None:
    if node in walk.stack:
        walk.cycles.append(walk.stack[walk.stack.index(node) :] + [node])
        return
    if node in walk.seen:
        return
    walk.seen.add(node)
    walk.stack.append(node)
    for target in walk.edges[node]:
        if target in walk.edges:
            _visit(target, walk)
    walk.stack.pop()


def cycles(edges: dict[str, list[str]]) -> list[list[str]]:
    walk = Walk(edges)
    for node in sorted(edges):
        _visit(node, walk)
    return walk.cycles


def _direction_violation(module: str, target: str) -> Violation | None:
    top = target.split(".")[0]
    if module.startswith(PACKAGE) and top in FORBIDDEN_TARGETS:
        return Violation(module, 0, "import_direction", target, 1, 0)
    if (
        (module == SESSION or module.startswith(SESSION + "."))
        and top not in sys.stdlib_module_names
        and target != SESSION
        and not target.startswith(SESSION + ".")
    ):
        return Violation(module, 0, "session_self_contained", target, 1, 0)
    if (
        (module == VAULT_RUNTIME or module.startswith(VAULT_RUNTIME + "."))
        and top not in sys.stdlib_module_names
        and target != VAULT_RUNTIME
        and not target.startswith(VAULT_RUNTIME + ".")
    ):
        return Violation(module, 0, "vault_runtime_self_contained", target, 1, 0)
    return None


def direction_violations(edges: dict[str, list[str]]) -> list[Violation]:
    found = []
    for module, targets in sorted(edges.items()):
        found.extend(v for t in targets if (v := _direction_violation(module, t)))
    return found


def runtime_edges_in_text(relative: str, text: str) -> list[Violation]:
    if not relative.startswith(PACKAGE + "/") or relative in EDGE_EXEMPT:
        return []
    if not RUNTIME_EDGE.search(text):
        return []
    return [
        Violation(relative, number, "runtime_edge", line.strip()[:60], 1, 0)
        for number, line in enumerate(text.splitlines(), 1)
        if RUNTIME_EDGE.search(line)
    ]


def violations_from_graph(edges: dict[str, list[str]], runtime: list[Violation]) -> list[Violation]:
    found = direction_violations(edges) + runtime
    for cycle in cycles(edges):
        found.append(Violation(cycle[0], 0, "import_cycle", " -> ".join(cycle), len(cycle), 0))
    return found
