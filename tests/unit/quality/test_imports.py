"""Import rules. Without them the package grows cycles, reaches into tests, or launches scripts."""

import ast
from pathlib import Path

import pytest

from slopmeister.errors import SlopmeisterError
from slopmeister.quality import imports, inventory
from slopmeister.quality.budgets import Violation
from tests.support.trees import write


def _graph(root: Path) -> dict[str, list[str]]:
    extracted: dict[str, tuple[list[tuple[str, str | None]], bool]] = {}
    for source in inventory.sources(root):
        if source.language != "python" or source.path.suffix != ".py":
            continue
        module = imports.module_name(str(source.path.relative_to(root)))
        is_package = source.path.name == "__init__.py"
        tree = ast.parse(source.path.read_text())
        extracted[module] = (imports.imported_names(tree, module, is_package), is_package)
    return imports.graph_from_imports(extracted)


def _import_violations(root: Path) -> list[Violation]:
    runtime = [
        item
        for source in inventory.sources(root)
        for item in imports.runtime_edges_in_text(
            str(source.path.relative_to(root)), source.path.read_text()
        )
    ]
    return imports.violations_from_graph(_graph(root), runtime)


def violations(root: Path) -> list[tuple[str, str]]:
    return sorted((v.metric, v.path) for v in _import_violations(root))


@pytest.mark.parametrize("prefix", ("slopmeister", "."))
def test_cycle_between_two_modules_is_reported(tmp_path: Path, prefix: str) -> None:
    write(tmp_path, "slopmeister/a.py", f"from {prefix} import b\n")
    write(tmp_path, "slopmeister/b.py", f"from {prefix} import a\n")
    assert imports.cycles(_graph(tmp_path)) == [["slopmeister.a", "slopmeister.b", "slopmeister.a"]]
    assert violations(tmp_path) == [("import_cycle", "slopmeister.a")]
    write(tmp_path, "slopmeister/b.py", "")
    assert violations(tmp_path) == []


def test_cycle_does_not_hide_the_next_import_from_the_same_module():
    edges = {"a": ["b"], "b": ["a", "c"], "c": ["b"]}
    assert imports.cycles(edges) == [["a", "b", "a"], ["b", "c", "b"]]


def test_package_importing_tests_is_reported(tmp_path: Path) -> None:
    write(tmp_path, "slopmeister/a.py", "from tests.support import trees\n")
    assert violations(tmp_path) == [("import_direction", "slopmeister.a")]


@pytest.mark.parametrize("prefix", ("slopmeister.", ".."))
def test_session_subpackage_may_import_only_itself(tmp_path: Path, prefix: str) -> None:
    write(tmp_path, "slopmeister/session/x.py", "from slopmeister.session import y\nimport json\n")
    write(tmp_path, "slopmeister/session/y.py", f"from {prefix}paths import ROOT\n")
    write(tmp_path, "slopmeister/paths.py", "ROOT = 1\n")
    assert violations(tmp_path) == [("session_self_contained", "slopmeister.session.y")]


@pytest.mark.parametrize("prefix", ("slopmeister.", "..."))
def test_vault_runtime_may_import_only_itself(tmp_path: Path, prefix: str) -> None:
    write(tmp_path, "slopmeister/vault/runtime/x.py", "from slopmeister.vault.runtime import y\n")
    write(tmp_path, "slopmeister/vault/runtime/y.py", f"from {prefix}paths import ROOT\n")
    write(tmp_path, "slopmeister/paths.py", "ROOT = 1\n")
    assert violations(tmp_path) == [("vault_runtime_self_contained", "slopmeister.vault.runtime.y")]


def test_launching_a_script_by_path_is_a_runtime_edge(tmp_path: Path) -> None:
    write(
        tmp_path,
        "slopmeister/a.py",
        'import subprocess\nsubprocess.run(["python3", "scripts/x.py"])\n',
    )
    write(tmp_path, "slopmeister/b.py", "import runpy\nrunpy.run_path('x')\n")
    assert violations(tmp_path) == [
        ("runtime_edge", "slopmeister/a.py"),
        ("runtime_edge", "slopmeister/b.py"),
    ]


def test_tests_may_import_the_package(tmp_path: Path) -> None:
    write(tmp_path, "slopmeister/a.py", "X = 1\n")
    write(tmp_path, "tests/unit/test_a.py", "from slopmeister.a import X\n")
    assert violations(tmp_path) == []


def test_relative_imports_use_the_initializer_package_and_the_module_parent(tmp_path: Path):
    write(tmp_path, "slopmeister/session/__init__.py", "from .entry import run\n")
    write(tmp_path, "slopmeister/session/entry.py", "from . import common\n")
    write(tmp_path, "slopmeister/session/common.py", "run = 1\n")
    edges = _graph(tmp_path)
    assert edges["slopmeister.session"] == ["slopmeister.session.entry"]
    assert edges["slopmeister.session.entry"] == ["slopmeister.session.common"]
    assert violations(tmp_path) == []


def test_over_deep_relative_import_has_a_module_diagnostic(tmp_path: Path):
    write(tmp_path, "slopmeister/session/x.py", "from ... import paths\n")
    with pytest.raises(SlopmeisterError, match="slopmeister.session.x.*beyond top-level"):
        violations(tmp_path)


@pytest.mark.parametrize(
    "subtree, sibling, metric",
    (
        ("session", "session_extra", "session_self_contained"),
        ("vault/runtime", "vault.runtime_extra", "vault_runtime_self_contained"),
    ),
)
def test_snapshot_boundary_does_not_include_a_sibling_prefix(
    tmp_path: Path, subtree: str, sibling: str, metric: str
):
    target = sibling.rsplit(".", 1)[-1]
    write(tmp_path, f"slopmeister/{subtree}/x.py", f"from ..{target} import Z\n")
    write(tmp_path, f"slopmeister/{sibling.replace('.', '/')}.py", "Z = 1\n")
    assert violations(tmp_path) == [(metric, "slopmeister." + subtree.replace("/", ".") + ".x")]


@pytest.mark.parametrize("subtree", ["session", "vault/runtime"])
@pytest.mark.parametrize(
    "statement", ["import yaml", "from yaml import safe_load", "import slopmeister_sibling"]
)
def test_delivered_runtime_rejects_third_party_imports(tmp_path, subtree, statement):
    write(tmp_path, f"slopmeister/{subtree}/entry.py", statement + "\n")
    found = _import_violations(tmp_path)
    assert len(found) == 1
    assert found[0].metric == subtree.replace("/", "_") + "_self_contained"
    assert found[0].symbol == statement.split()[1]


@pytest.mark.parametrize("subtree", ["session", "vault/runtime"])
def test_delivered_runtime_accepts_standard_library(tmp_path, subtree):
    write(tmp_path, f"slopmeister/{subtree}/entry.py", "import json\nfrom pathlib import Path\n")
    assert violations(tmp_path) == []


def test_delivered_internal_package_alias_is_resolved_without_allowing_third_party(tmp_path):
    write(tmp_path, "slopmeister/session/service_actions/__init__.py", "")
    write(tmp_path, "slopmeister/session/service_actions/constants.py", "VALUE = 1\n")
    entry = "slopmeister/session/entry.py"
    write(tmp_path, entry, "from service_actions.constants import VALUE\n")
    edges = _graph(tmp_path)
    assert edges["slopmeister.session.entry"] == ["slopmeister.session.service_actions.constants"]
    assert violations(tmp_path) == []
    write(tmp_path, entry, "from service_actions_other import VALUE\n")
    assert violations(tmp_path) == [("session_self_contained", "slopmeister.session.entry")]


@pytest.mark.parametrize("statement", ["sys.path.append('x')", "runpy.run_module('x')"])
def test_other_runtime_loading_forms_are_rejected(tmp_path, statement):
    write(tmp_path, "slopmeister/entry.py", statement + "\n")
    assert violations(tmp_path) == [("runtime_edge", "slopmeister/entry.py")]
