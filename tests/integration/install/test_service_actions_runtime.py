"""Runtime admission keeps missing local tools out of provider diagnosis."""

import ast
from pathlib import Path
import sys

from slopmeister.session.service_actions import runtime


def test_runtime_entry_modules_parse_before_python_floor_check():
    root = Path(runtime.__file__).parent
    entry_modules = (
        "supervisor.py",
        "runtime.py",
        "asc.py",
        "process.py",
        "arguments.py",
        "operations.py",
        "jira.py",
        "jira_find.py",
        "jira_issue.py",
        "jira_related.py",
        "confluence_common.py",
        "wire.py",
        "constants.py",
    )
    for name in entry_modules:
        path = root / name
        tree = ast.parse(path.read_text(), filename=str(path), feature_version=(3, 13))
        for node in tree.body:
            if isinstance(node, ast.ImportFrom) and node.level == 1 and node.module:
                dependency = root / (node.module + ".py")
                ast.parse(dependency.read_text(), filename=str(dependency), feature_version=(3, 13))


def _present_tools(monkeypatch):
    monkeypatch.setattr(runtime, "PYTHON", Path(sys.executable))
    monkeypatch.setattr(runtime, "OP", Path("/bin/sh"))
    monkeypatch.setattr(runtime, "CURL", Path("/usr/bin/curl"))
    monkeypatch.setattr(runtime, "_python_capabilities", lambda: True)
    monkeypatch.setattr(runtime, "_curl_capabilities", lambda: True)


def test_provider_that_cannot_start_is_a_local_prerequisite(monkeypatch, tmp_path):
    """Bug: a provider that loads and dies silently is reported as a credential failure."""
    _present_tools(monkeypatch)
    package = tmp_path / "service_actions"
    package.mkdir()
    (package / "__init__.py").write_text("")
    (package / "provider.py").write_text('if __name__ == "__main__":\n    raise SystemExit(1)\n')
    assert runtime.missing(module_root=tmp_path) == ["provider module"]
    (package / "provider.py").unlink()
    assert runtime.missing(module_root=tmp_path) == ["provider module"]
    (package / "provider.py").write_text("pass\n")
    assert runtime.missing(module_root=tmp_path) == ["provider module"]
    (package / "provider.py").write_text("print()\n")
    assert runtime.missing(module_root=tmp_path) == ["provider module"]
    (package / "provider.py").write_text("print('not a result')\n")
    assert runtime.missing(module_root=tmp_path) == ["provider module"]


def test_loadable_provider_adds_nothing(monkeypatch):
    """Bug: the start check reports every healthy reader as broken."""
    _present_tools(monkeypatch)
    root = Path(runtime.__file__).resolve().parents[1]
    assert runtime.missing(module_root=root) == []
