"""Test scratch sits where the installer accepts directory sessions."""

import os
from pathlib import Path
import subprocess
import sys
import tempfile

import pytest

from slopmeister.install.preflight import directory_parent
from tests.support.repos import scratch_repo

INNER = "SLOPMEISTER_TEST_EXPECTED_TMPDIR"


@pytest.mark.parametrize("place", ["git-checkout", "symlink", "clean"])
def test_scratch_leaves_a_root_the_installer_refuses(place, tmp_path):
    """A launched worktree points TMPDIR into its Git checkout, where directory sessions fail."""
    if (expected := os.environ.get(INNER)) is not None:
        resolved = Path(tempfile.gettempdir()).resolve()
        directory_parent(resolved / "session")
        assert os.environ["TMPDIR"] == expected
        assert resolved == Path(expected).resolve()
        return
    parent = scratch_repo(tmp_path / "checkout") if place == "git-checkout" else tmp_path
    if place == "symlink":
        parent = tmp_path / "project"
        parent.mkdir()
        (parent / "AGENTS.md").write_text("project instructions\n")
    root = parent / "scratch"
    root.mkdir()
    if place == "symlink":
        # Pytest resolves the root, so a link from outside into a project is refused too.
        (tmp_path / "link").symlink_to(root)
        root = tmp_path / "link"
    # A refused root moves to /tmp, and an accepted one, such as the gate's own run folder, stays.
    expected = str(root) if place == "clean" else str(Path("/tmp").resolve())
    # Give the inner run its own basetemp so concurrent runs do not race in /tmp/pytest-of-<user>.
    done = subprocess.run(
        [sys.executable, "-m", "pytest", "-q", "-p", "no:cacheprovider", "-n", "0",
         f"--basetemp={tmp_path / 'basetemp'}",
         f"{__file__}::{test_scratch_leaves_a_root_the_installer_refuses.__name__}[{place}]"],
        cwd=Path(__file__).resolve().parents[3],
        env=dict(os.environ, TMPDIR=str(root), **{INNER: expected}),
        capture_output=True, text=True, check=False, timeout=50,
    )  # fmt: skip
    assert done.returncode == 0, done.stdout + done.stderr
    assert "1 passed" in done.stdout
