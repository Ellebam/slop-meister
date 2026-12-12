"""Regression classification probes the resolved base safely within its time cap."""

import os
from pathlib import Path
import signal
import subprocess
import sys
import time

from slopmeister.check import diagnostics, ownership, regression
from slopmeister.check.diagnostics import FailureItem

ROOT = Path(__file__).resolve().parents[3]


def _git(repo: Path, *args: str) -> str:
    return subprocess.run(
        ["git", "-C", str(repo), *args], capture_output=True, text=True, check=True
    ).stdout.strip()


def _make_repo(tmp_path: Path) -> tuple[Path, str]:
    repo = tmp_path / "repo"
    repo.mkdir()
    (repo / ".venv").symlink_to(ROOT / ".venv")
    _git(repo, "init", "-q", "-b", "main")
    _git(repo, "config", "user.email", "test@example.com")
    _git(repo, "config", "user.name", "Test")
    (repo / "app.py").write_text("def value() -> int:\n    return 1\n")
    (repo / "test_app.py").write_text(
        "from pathlib import Path\n"
        "import pytest\n"
        "import app\n\n"
        "def test_ok() -> None:\n    assert app.value() == 1\n\n"
        "def test_pre() -> None:\n    assert 1 == 2\n\n"
        "def test_venv() -> None:\n"
        "    assert Path('.venv/bin/python').exists() and app.value() == 1\n\n"
        "@pytest.mark.skip(reason='skipped on main')\n"
        "def test_skipped() -> None:\n    assert False\n"
    )
    _git(repo, "add", "app.py", "test_app.py")
    _git(repo, "commit", "-qm", "Initial commit")
    return repo, _git(repo, "rev-parse", "HEAD")


def test_classify_pytest_regression_preexisting_venv_push_and_new(
    tmp_path: Path, monkeypatch
) -> None:
    monkeypatch.setenv("PYTEST_ADDOPTS", "-rpfE --durations=25")
    repo, base_sha = _make_repo(tmp_path)
    _git(repo, "checkout", "-qb", "feature")
    (repo / "app.py").write_text("def value() -> int:\n    return 99\n")
    (repo / "test_app.py").write_text((repo / "test_app.py").read_text() + "# touched\n")
    (repo / "test_new.py").write_text("def test_brand_new() -> None:\n    assert False\n")
    _git(repo, "add", "app.py", "test_app.py", "test_new.py")
    _git(repo, "commit", "-qm", "Break app.value and add new test")

    items = [
        FailureItem("pytest-unit", "test_app.py::test_ok", "test_app.py", 6, "assert 99 == 1"),
        FailureItem("pytest-unit", "test_app.py::test_pre", "test_app.py", 9, "assert 1 == 2"),
        FailureItem("pytest-unit", "test_app.py::test_venv", "test_app.py", 12, "assert False"),
        FailureItem("pytest-unit", "test_new.py::test_brand_new", "test_new.py", 2, "assert False"),
    ]
    out = regression.classify_failures(items, repo, {})
    assert [it.regression for it in out] == [
        regression.REGRESSION,
        regression.PRE_EXISTING,
        regression.REGRESSION,
        regression.NEW_ON_BRANCH,
    ]
    # Push-to-main event with GITHUB_EVENT_BEFORE still detects the regression.
    push_env = {"GITHUB_EVENT_NAME": "push", "GITHUB_EVENT_BEFORE": base_sha}
    push_out = regression.classify_failures([items[0]], repo, push_env)
    assert push_out[0].regression == regression.REGRESSION


def test_classify_different_base_error_signature_is_unknown(tmp_path: Path) -> None:
    repo, _ = _make_repo(tmp_path)
    _git(repo, "checkout", "-qb", "feature")
    text = (repo / "test_app.py").read_text()
    text = text.replace("assert 1 == 2", "assert False, 'branch workflow state'")
    text = text.replace("@pytest.mark.skip(reason='skipped on main')\n", "")
    (repo / "test_app.py").write_text(text)
    _git(repo, "add", "test_app.py")
    _git(repo, "commit", "-qm", "Change assertion message and unskip test")
    diff_assert = FailureItem(
        "pytest-unit",
        "test_app.py::test_pre",
        "test_app.py",
        9,
        "AssertionError: branch workflow state",
    )
    unskipped = FailureItem(
        "pytest-unit", "test_app.py::test_skipped", "test_app.py", 14, "assert False"
    )
    out = regression.classify_failures([diff_assert, unskipped], repo, {})
    assert [it.regression for it in out] == [regression.UNKNOWN, regression.UNKNOWN]


def test_classify_ruff_regression_and_no_git_fallback(tmp_path: Path) -> None:
    repo, _ = _make_repo(tmp_path)
    _git(repo, "checkout", "-qb", "feature")
    (repo / "app.py").write_text("import os\n\ndef value() -> int:\n    return 1\n")
    _git(repo, "add", "app.py")
    _git(repo, "commit", "-qm", "Add unused import")
    item = FailureItem("ruff", "F401", "app.py", 1, "`os` imported but unused")
    out = regression.classify_failures([item], repo, {})
    assert out[0].regression == regression.REGRESSION

    plain = tmp_path / "plain"
    plain.mkdir()
    fallback = regression.classify_failures([item], plain, {})
    assert fallback[0].regression == regression.UNKNOWN


def test_probe_timeout_stops_forked_grandchild_and_cleans_up(tmp_path: Path) -> None:
    """Escaping bug: a plain subprocess timeout left grandchild processes alive."""
    grandchild_pid_file = tmp_path / "grandchild.pid"
    script = (
        "import subprocess, sys, time\n"
        "from pathlib import Path\n"
        f"child = subprocess.Popen([sys.executable, '-c', 'import time; time.sleep(30)'])\n"
        f"Path({str(grandchild_pid_file)!r}).write_text(str(child.pid))\n"
        "time.sleep(30)\n"
    )
    deadline = time.monotonic() + 0.5
    rc, _, timed_out = regression._run_owned_probe(
        [sys.executable, "-c", script], tmp_path, deadline
    )
    assert timed_out and rc == 124
    pid = int(grandchild_pid_file.read_text())
    try:
        assert ownership.identity(pid) is None
    finally:
        if ownership.identity(pid):
            os.kill(pid, signal.SIGKILL)
    assert diagnostics.parse_log("pytest-unit", tmp_path / "missing.log", 1, tmp_path)[
        0
    ].message.startswith("missing log")
