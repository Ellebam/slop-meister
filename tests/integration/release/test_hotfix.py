"""Only a change confined to one crate can take the fast path."""

import os
from pathlib import Path
import subprocess

import pytest

from tests.support.repos import GIT_ENV, git, scratch_repo

SCRIPT = Path(__file__).resolve().parents[3] / ".github/scripts/hotfix.sh"


def run(repo: Path, base: str, *changes: str) -> subprocess.CompletedProcess[str]:
    for name in changes:
        path = repo / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text("changed")
    if changes:
        git(repo, "add", ".")
        git(repo, "commit", "-qm", "Change source")
    return subprocess.run(
        ["bash", str(SCRIPT), base],
        cwd=repo,
        env=os.environ | GIT_ENV | {"PATH": f"{repo.parent}:{os.environ['PATH']}"},
        text=True,
        capture_output=True,
    )


@pytest.fixture
def repo(tmp_path: Path) -> Path:
    cargo = tmp_path / "cargo"
    cargo.write_text('#!/bin/sh\necho "cargo $*"\nexit 42\n')
    cargo.chmod(0o700)
    return scratch_repo(tmp_path / "work")


def test_only_changed_crate_runs_and_failure_blocks_build(repo: Path) -> None:
    base = git(repo, "rev-parse", "HEAD").strip()
    result = run(repo, base, "crates/slop-session/src/lib.rs", "crates/slop-session/src/a/b.rs")
    assert result.stdout.strip() == "cargo test --locked -p slop-session"
    assert result.returncode == 42


@pytest.mark.parametrize(
    "extra",
    ["Cargo.lock", "crates/slop/src/main.rs", "crates/slop-core/src/a\nb.rs"],
)
def test_ineligible_diff_stops_before_cargo(repo: Path, extra: str) -> None:
    base = git(repo, "rev-parse", "HEAD").strip()
    result = run(repo, base, "crates/slop-core/src/lib.rs", extra)
    assert result.returncode != 0 and "one crate" in result.stderr
    assert not result.stdout


def test_moving_a_file_into_a_crate_does_not_hide_its_origin(repo: Path) -> None:
    base = git(repo, "rev-parse", "HEAD").strip()
    path = repo / "crates/slop/src/main.rs"
    path.parent.mkdir(parents=True)
    (repo / "README.md").rename(path)
    git(repo, "add", ".")
    git(repo, "commit", "-qm", "Rename into crate")
    result = run(repo, base)
    assert result.returncode != 0 and "one crate" in result.stderr
    assert not result.stdout
