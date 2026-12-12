"""Integration tests for changed-lines mutation testing and interrupt cleanup."""

import os
from pathlib import Path
import signal
import subprocess
import sys
import time

from slopmeister.check import mutate, ownership

ROOT = Path(__file__).resolve().parents[3]
MUTMUT_BIN = ROOT / ".venv" / "bin" / "mutmut"


def _git(repo: Path, *args: str) -> None:
    subprocess.run(
        ["git", "-C", str(repo), *args],
        check=True,
        capture_output=True,
        text=True,
        env={
            **os.environ,
            "GIT_AUTHOR_NAME": "Test",
            "GIT_AUTHOR_EMAIL": "test@example.invalid",
            "GIT_COMMITTER_NAME": "Test",
            "GIT_COMMITTER_EMAIL": "test@example.invalid",
        },
    )


def _sample_repo(tmp_path: Path) -> Path:
    repo = tmp_path / "repo"
    (repo / "slopmeister").mkdir(parents=True)
    (repo / "tests" / "unit").mkdir(parents=True)
    (repo / "slopmeister" / "__init__.py").write_text("")
    (repo / "slopmeister" / "calc.py").write_text("def add(a: int, b: int) -> int:\n    return 0\n")
    (repo / "tests" / "unit" / "test_calc.py").write_text(
        "from slopmeister.calc import add\n\ndef test_add() -> None:\n    assert add(0, 0) == 0\n"
    )
    (repo / "pyproject.toml").write_text('[project]\nname = "demo"\nversion = "0.1.0"\n')
    _git(repo, "init", "-b", "main")
    _git(repo, "add", ".")
    _git(repo, "commit", "-m", "Initial")
    (repo / "slopmeister" / "calc.py").write_text(
        "def add(a: int, b: int) -> int:\n    return a + b\n"
    )
    return repo


def test_mutate_reports_surviving_mutant_on_weak_test_and_passes_when_strengthened(
    tmp_path: Path, capsys
) -> None:
    repo = _sample_repo(tmp_path)
    targets = mutate.changed_targets(repo, "HEAD", {})
    assert len(targets) == 1 and targets[0].path == "slopmeister/calc.py"
    rc = mutate.run_mutate(repo, targets, ["tests/unit"], timeout=60, mutmut_bin=MUTMUT_BIN)
    out = capsys.readouterr().out
    assert rc == 1, out
    assert "SURVIVED" in out and "slopmeister/calc.py:2" in out
    assert "strengthen a test" in out
    assert not (repo / "mutants").exists()

    (repo / "tests" / "unit" / "test_calc.py").write_text(
        "from slopmeister.calc import add\n\ndef test_add() -> None:\n    assert add(2, 3) == 5\n"
    )
    rc_strong = mutate.run_mutate(repo, targets, ["tests/unit"], timeout=60, mutmut_bin=MUTMUT_BIN)
    out_strong = capsys.readouterr().out
    assert rc_strong == 0, out_strong
    assert "survived_on_changed_lines=0" in out_strong
    assert not (repo / "mutants").exists()


def _fake_slow_mutmut(tmp_path: Path) -> tuple[Path, Path, Path]:
    pid_file, ready, fake_mutmut = tmp_path / "child.pid", tmp_path / "ready", tmp_path / "mutmut"
    fake_mutmut.write_text(
        f"#!{sys.executable}\nimport os, time\nfrom pathlib import Path\n"
        f"Path({str(pid_file)!r}).write_text(str(os.getpid()))\n"
        f"Path({str(ready)!r}).touch()\ntime.sleep(30)\n"
    )
    fake_mutmut.chmod(0o700)
    return pid_file, ready, fake_mutmut


def test_mutate_interrupt_stops_child_group_and_removes_temp_copy(tmp_path: Path) -> None:
    repo, scratch = _sample_repo(tmp_path), tmp_path / "scratch"
    scratch.mkdir()
    pid_file, ready, fake_mutmut = _fake_slow_mutmut(tmp_path)
    driver = (
        "from pathlib import Path\nfrom slopmeister.check import mutate\n"
        f"repo = Path({str(repo)!r})\ntargets = mutate.changed_targets(repo, 'HEAD', {{}})\n"
        f"mutate.run_mutate(repo, targets, ['tests/unit'], timeout=30, "
        f"mutmut_bin=Path({str(fake_mutmut)!r}))\n"
    )
    env = {**os.environ, "TMPDIR": str(scratch), "PYTHONPATH": str(ROOT)}
    proc = subprocess.Popen([sys.executable, "-c", driver], env=env, text=True)
    try:
        deadline = time.monotonic() + 10
        while not ready.exists():
            assert proc.poll() is None and time.monotonic() < deadline
            time.sleep(0.02)
        child_pid = int(pid_file.read_text())
        proc.send_signal(signal.SIGINT)
        proc.wait(timeout=10)
        assert ownership.identity(child_pid) is None
        assert list(scratch.glob("slopmeister-mutate-*")) == []
    finally:
        if proc.poll() is None:
            proc.kill()
            proc.wait(timeout=5)


def test_mutate_ignores_enclosing_parent_pytest_config_in_tmpdir(
    tmp_path: Path, monkeypatch, capsys
) -> None:
    """Escaping bug: TMPDIR inside another checkout let pytest load the parent's pythonpath."""
    enclosing = tmp_path / "other-checkout"
    (enclosing / "slopmeister").mkdir(parents=True)
    (enclosing / "slopmeister" / "__init__.py").write_text("")
    (enclosing / "slopmeister" / "cli.py").write_text("X = 1\n")
    (enclosing / "pyproject.toml").write_text('[tool.pytest.ini_options]\npythonpath = ["."]\n')
    scratch = enclosing / ".slopmeister-tmp"
    scratch.mkdir()
    monkeypatch.setenv("TMPDIR", str(scratch))

    repo = _sample_repo(tmp_path)
    targets = mutate.changed_targets(repo, "HEAD", {})
    rc = mutate.run_mutate(repo, targets, ["tests/unit"], timeout=60, mutmut_bin=MUTMUT_BIN)
    out = capsys.readouterr().out
    assert rc == 1, out
    assert "SURVIVED" in out and "slopmeister/calc.py:2" in out
    assert list(scratch.glob("slopmeister-mutate-*")) == []


def test_mutate_sigterm_during_show_removes_temp_copy(tmp_path: Path) -> None:
    """Escaping bug: SIGTERM outside _run_bounded skipped finally and left slopmeister-mutate-*."""
    repo, scratch = _sample_repo(tmp_path), tmp_path / "scratch-term"
    scratch.mkdir()
    ready, fake_mutmut = tmp_path / "show-ready", tmp_path / "fake-show-mutmut"
    fake_mutmut.write_text(
        f"#!{sys.executable}\nimport sys, time\nfrom pathlib import Path\n"
        "cmd = sys.argv[1] if len(sys.argv) > 1 else ''\n"
        "if cmd == 'results': print('    slopmeister.calc.x_add__mutmut_1: survived')\n"
        "elif cmd == 'show':\n"
        f"    Path({str(ready)!r}).touch()\n"
        "    time.sleep(30)\n"
    )
    fake_mutmut.chmod(0o700)
    driver = (
        "from pathlib import Path\nfrom slopmeister.check import mutate\n"
        f"repo = Path({str(repo)!r})\ntargets = mutate.changed_targets(repo, 'HEAD', {{}})\n"
        f"mutate.run_mutate(repo, targets, ['tests/unit'], timeout=30, "
        f"mutmut_bin=Path({str(fake_mutmut)!r}))\n"
    )
    env = {**os.environ, "TMPDIR": str(scratch), "PYTHONPATH": str(ROOT)}
    proc = subprocess.Popen([sys.executable, "-c", driver], env=env, text=True)
    try:
        deadline = time.monotonic() + 10
        while not ready.exists():
            assert proc.poll() is None and time.monotonic() < deadline
            time.sleep(0.02)
        proc.send_signal(signal.SIGTERM)
        proc.wait(timeout=10)
        assert list(scratch.glob("slopmeister-mutate-*")) == []
    finally:
        if proc.poll() is None:
            proc.kill()
            proc.wait(timeout=5)


def test_mutate_decorated_method_reports_exact_changed_line(tmp_path: Path, capsys) -> None:
    """Decorated functions map survivor lines accurately on x-prefix modules."""
    repo = tmp_path / "deco-repo"
    (repo / "slopmeister").mkdir(parents=True)
    (repo / "tests" / "unit").mkdir(parents=True)
    (repo / "slopmeister" / "__init__.py").write_text("")
    header = "# header\nclass Box:\n    @staticmethod\n    def add(a: int, b: int) -> int:\n"
    (repo / "slopmeister" / "xdg.py").write_text(f"{header}        return 0\n")
    (repo / "tests" / "unit" / "test_xdg.py").write_text(
        "from slopmeister.xdg import Box\n\n"
        "def test_add() -> None:\n    assert Box.add(0, 0) == 0\n"
    )
    (repo / "pyproject.toml").write_text('[project]\nname = "demo"\nversion = "0.1.0"\n')
    _git(repo, "init", "-b", "main")
    _git(repo, "add", ".")
    _git(repo, "commit", "-m", "Init")
    (repo / "slopmeister" / "xdg.py").write_text(f"{header}        return a + b\n")
    targets = mutate.changed_targets(repo, "HEAD", {})
    rc = mutate.run_mutate(repo, targets, ["tests/unit"], timeout=60, mutmut_bin=MUTMUT_BIN)
    out = capsys.readouterr().out
    assert rc == 1 and "SURVIVED" in out and "slopmeister/xdg.py:5" in out, out


def test_mutate_timeout_stops_children_and_removes_temp_copy(
    tmp_path: Path, monkeypatch, capsys
) -> None:
    repo, scratch = _sample_repo(tmp_path), tmp_path / "timeout-scratch"
    scratch.mkdir()
    monkeypatch.setenv("TMPDIR", str(scratch))
    pid_file, _, fake_mutmut = _fake_slow_mutmut(tmp_path)
    targets = mutate.changed_targets(repo, "HEAD", {})
    rc_to = mutate.run_mutate(repo, targets, ["tests/unit"], timeout=1, mutmut_bin=fake_mutmut)
    assert rc_to == 1 and "timed out" in capsys.readouterr().out
    if pid_file.exists():
        assert ownership.identity(int(pid_file.read_text())) is None
    assert list(scratch.glob("slopmeister-mutate-*")) == []


def test_mutate_ignores_unchanged_line_survivor_and_fails_on_changed_line_survivor(
    tmp_path: Path, capsys
) -> None:
    """A surviving mutant on an unchanged line exits 0; one on a changed line exits 1."""
    repo = tmp_path / "line-filter-repo"
    (repo / "slopmeister").mkdir(parents=True)
    (repo / "tests" / "unit").mkdir(parents=True)
    (repo / "slopmeister" / "__init__.py").write_text("")
    (repo / "slopmeister" / "calc.py").write_text(
        "def compute(a: int, b: int) -> int:\n    unchanged = a + 0\n    return unchanged + 0\n"
    )
    (repo / "tests" / "unit" / "test_calc.py").write_text(
        "from slopmeister.calc import compute\n\n"
        "def test_compute() -> None:\n"
        "    assert compute(0, 5) == 5\n"
    )
    (repo / "pyproject.toml").write_text('[project]\nname = "demo"\nversion = "0.1.0"\n')
    _git(repo, "init", "-b", "main")
    _git(repo, "add", ".")
    _git(repo, "commit", "-m", "Init")
    (repo / "slopmeister" / "calc.py").write_text(
        "def compute(a: int, b: int) -> int:\n    unchanged = a + 0\n    return unchanged + b\n"
    )
    targets = mutate.changed_targets(repo, "HEAD", {})
    assert len(targets) == 1 and targets[0].lines == frozenset({3})
    rc_ok = mutate.run_mutate(repo, targets, ["tests/unit"], timeout=60, mutmut_bin=MUTMUT_BIN)
    out_ok = capsys.readouterr().out
    assert rc_ok == 0 and "survived_on_changed_lines=0" in out_ok, out_ok

    (repo / "tests" / "unit" / "test_calc.py").write_text(
        "from slopmeister.calc import compute\n\n"
        "def test_compute() -> None:\n"
        "    assert compute(0, 0) == 0\n"
    )
    rc_fail = mutate.run_mutate(repo, targets, ["tests/unit"], timeout=60, mutmut_bin=MUTMUT_BIN)
    out_fail = capsys.readouterr().out
    assert rc_fail == 1 and "SURVIVED" in out_fail and "slopmeister/calc.py:3" in out_fail, out_fail


def test_mutate_comment_above_def_reports_exact_changed_line(tmp_path: Path, capsys) -> None:
    """A comment line right above a changed def must not shift survivor line mapping."""
    repo = tmp_path / "comment-above-def-repo"
    (repo / "slopmeister").mkdir(parents=True)
    (repo / "tests" / "unit").mkdir(parents=True)
    (repo / "slopmeister" / "__init__.py").write_text("")
    prefix = "def helper() -> int:\n    return 1\n\n# comment right above def\n"
    (repo / "slopmeister" / "calc.py").write_text(
        f"{prefix}def add(a: int, b: int) -> int:\n    return 0\n"
    )
    (repo / "tests" / "unit" / "test_calc.py").write_text(
        "from slopmeister.calc import add\n\ndef test_add() -> None:\n    assert add(0, 0) == 0\n"
    )
    (repo / "pyproject.toml").write_text('[project]\nname = "demo"\nversion = "0.1.0"\n')
    _git(repo, "init", "-b", "main")
    _git(repo, "add", ".")
    _git(repo, "commit", "-m", "Init")
    (repo / "slopmeister" / "calc.py").write_text(
        f"{prefix}def add(a: int, b: int) -> int:\n    return a + b\n"
    )
    targets = mutate.changed_targets(repo, "HEAD", {})
    assert len(targets) == 1 and targets[0].lines == frozenset({6})
    rc = mutate.run_mutate(repo, targets, ["tests/unit"], timeout=60, mutmut_bin=MUTMUT_BIN)
    out = capsys.readouterr().out
    assert rc == 1 and "SURVIVED" in out and "slopmeister/calc.py:6" in out, out
