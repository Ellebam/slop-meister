"""`slopmeister quality`, exit 1 on any uncovered violation or any identifier or style finding."""

import argparse
import ast
from collections.abc import Sequence
import json
from pathlib import Path
import sys

from slopmeister.errors import EXIT_FAILURE
from slopmeister.paths import ROOT
from slopmeister.quality import allowlist, budgets, identifiers, imports, inventory, style
from slopmeister.quality.budgets import HARD_MAX_LINES, Violation


def _measure_python(
    source: inventory.Source,
    relative: str,
    extracted: dict[str, tuple[list[tuple[str, str | None]], bool]],
    runtime: list[Violation],
) -> list[Violation]:
    text = source.path.read_text()
    runtime.extend(imports.runtime_edges_in_text(relative, text))
    try:
        tree = ast.parse(text)
    except SyntaxError as error:
        return [Violation(relative, error.lineno or 1, "syntax", error.msg, 1, 0)]
    if source.path.suffix == ".py":
        module = imports.module_name(relative)
        is_package = source.path.name == "__init__.py"
        extracted[module] = (imports.imported_names(tree, module, is_package), is_package)
    return budgets.python_violations(source, relative, text=text, tree=tree)


def all_violations(root: Path, *, sources: list[inventory.Source] | None = None) -> list[Violation]:
    listed = inventory.sources(root) if sources is None else sources
    extracted: dict[str, tuple[list[tuple[str, str | None]], bool]] = {}
    runtime: list[Violation] = []
    found = []
    for source in listed:
        relative = str(source.path.relative_to(root))
        if source.language == "python":
            found.extend(_measure_python(source, relative, extracted, runtime))
            continue
        found.extend(budgets.measure(source, root))
        if relative.startswith(imports.PACKAGE + "/") and relative not in imports.EDGE_EXEMPT:
            runtime.extend(imports.runtime_edges_in_text(relative, source.path.read_text()))
    edges = imports.graph_from_imports(extracted)
    found.extend(imports.violations_from_graph(edges, runtime))
    found.extend(budgets.loaded_violations(root))
    return sorted(found, key=lambda v: (v.path, v.line, v.metric))


def inventory_report(
    root: Path,
    violations: list[Violation],
    entries: list[allowlist.Entry],
    *,
    paths: list[str] | None = None,
) -> str:
    over_hard = [
        violation
        for violation in violations
        if violation.metric == "file_lines" and violation.value > HARD_MAX_LINES
    ]
    report = {
        "files": inventory.summary(root, paths=paths),
        f"oversized_{HARD_MAX_LINES}": len(over_hard),
        "cycles": sum(violation.metric == "import_cycle" for violation in violations),
        "runtime_edges_py_to_py": sum(
            violation.metric == "runtime_edge" for violation in violations
        ),
        "allowlist": [
            {
                "path": entry.path,
                "metric": entry.metric,
                "ceiling": entry.ceiling,
                "target": entry.target,
                "owner": entry.owner,
            }
            for entry in entries
        ],
    }
    return json.dumps(report, indent=1)


def main(argv: Sequence[str]) -> int:
    parser = argparse.ArgumentParser(prog="slopmeister quality")
    parser.add_argument("--root", type=Path, default=ROOT)
    parser.add_argument("--inventory", action="store_true", help="print the inventory summary")
    parser.add_argument("--pr-text", type=Path, help="also check this pull request text")
    args = parser.parse_args(argv)
    root = args.root.resolve()
    # Other checks print paths and symbols. Refuse private content before they can echo it.
    paths = inventory.committable(root)
    private = identifiers.findings(root, args.pr_text, paths=paths)
    if private:
        for finding in private:
            print(finding)
        return EXIT_FAILURE
    entries = allowlist.load(root)
    sources = inventory.sources(root, paths=paths)
    violations = all_violations(root, sources=sources)
    remaining, notes = allowlist.apply(violations, entries)
    if args.inventory:
        print(inventory_report(root, violations, entries, paths=paths))
    for violation in remaining:
        print(violation.render())
    for note in notes:
        print(note)
    # Writing rules remain outside the numeric budget allowlist.
    rules = style.findings(root, paths)
    for finding in rules:
        print(finding)
    if remaining or notes or rules:
        return EXIT_FAILURE
    print(f"quality: ok, {len(sources)} files, {len(entries)} allowlist entries", file=sys.stdout)
    return 0
