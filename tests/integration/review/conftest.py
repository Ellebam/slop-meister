"""Isolate review artifacts and installed reviewer binaries."""

import argparse
from pathlib import Path
import subprocess
import sys

import pytest

import slopmeister.review.run as review_run
from slopmeister.slots import allocation, tester
from tests.support.repos import git, scratch_repo


@pytest.fixture(autouse=True)
def isolated_state_dir(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    home = tmp_path / "home"
    home.mkdir()
    monkeypatch.setenv("HOME", str(home))
    monkeypatch.setenv("XDG_STATE_HOME", str(tmp_path / "state"))
    popen = subprocess.Popen

    def isolated(argv, *args, **kwargs):
        if isinstance(argv, (list, tuple)) and Path(argv[0]).name in {"claude", "codex", "agy"}:
            executable = Path(argv[0])
            assert executable.is_absolute() and executable.is_relative_to(tmp_path)
        return popen(argv, *args, **kwargs)

    monkeypatch.setattr(subprocess, "Popen", isolated)


@pytest.fixture(autouse=True)
def placeholder_worktree(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    """Only a repository under the test's own directory is read, never this checkout."""
    real = review_run._worktree

    def worktree(cwd: str) -> tuple[str, bool]:
        own = Path(cwd).resolve().is_relative_to(tmp_path.resolve())
        return real(cwd) if own else ("tree", False)

    monkeypatch.setattr(review_run, "_worktree", worktree)


PLOT = '[plot]\nbase="code"\n[target]\ntasks="github"\n[target.repository]\ncommit="allow"\n'


@pytest.fixture
def borrowed(tmp_path, monkeypatch):
    """A check must reset and return the allocated worker slot, without a second claim."""
    repo = scratch_repo(tmp_path / "subject")
    program = """import os, sys
from pathlib import Path
phase = os.environ.get('SLOPMEISTER_SLOT_PHASE', '')
data = Path(os.environ['SLOT_DATA'])
assert Path('.slot.env').is_file(), 'missing allocation'
if (data / ('fail-' + phase)).exists():
    raise SystemExit(17)
if (data / 'ignore-phase').exists():
    sys.exit(0)
if phase == 'reset':
    (data / 'sentinel').write_text('clean')
if phase == 'ready':
    (data / 'ready').touch()
print('SLOPMEISTER_SLOT_PHASE_OK=' + phase)
"""
    (repo / "prepare.py").write_text(program)
    git(repo, "add", "prepare.py")
    git(repo, "commit", "-qm", "Add reset fixture")
    plots = tmp_path / "plots/scratch"
    plots.mkdir(parents=True)
    (plots / "plot.toml").write_text(
        PLOT
        + '[slots]\nmax=1\nsetup=["'
        + sys.executable
        + '","prepare.py"]\n[slots.ports]\nWEB=42000\n'
    )
    worker = repo / ".worktrees/scratch-one"
    git(repo, "worktree", "add", "-q", "-b", worker.name, str(worker))
    data = tmp_path / "slots/scratch-slot1"
    data.mkdir(parents=True)
    item = allocation.Claim(
        allocation.Live("scratch", 1, worker.name, worker), data, None, {"WEB": 42001}
    )
    allocation.write(data / ".slot.env", item)
    allocation.write(worker / ".slot.env", item)
    exclude = Path(git(worker, "rev-parse", "--git-path", "info/exclude").strip())
    exclude.write_text(exclude.read_text() + "\n.slot.env\n")
    (data / "sentinel").write_text("worker leftovers")
    guide = tmp_path / "guide.md"
    guide.write_text("### Scenario basic: Read subject\nRead README.md.\n")
    monkeypatch.setenv("PLOT_DECLARATIONS", str(plots.parent))
    monkeypatch.setenv("SLOT_STATE_DIR", str(data.parent))
    monkeypatch.setattr(allocation, "bound_ports", lambda: [])
    monkeypatch.setattr(tester.occupants, "census", lambda checkout: [])
    return (
        worker,
        data,
        argparse.Namespace(
            cwd=str(worker), guide=str(guide), subject_manifest=None, slot_target="scratch"
        ),
    )
