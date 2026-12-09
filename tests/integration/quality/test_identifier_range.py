"""The branch range, branch name and pull request text checks of `slopmeister quality`."""

from collections.abc import Callable
import os
from pathlib import Path
import re
import resource
import subprocess
import sys

import pytest

from tests.support.repos import git, scratch_repo

ROOT = Path(__file__).resolve().parents[3]
PROBE = "sample-customer"
MIB = 1024**2
ADDRESS_LIMIT = pytest.mark.skipif(sys.platform != "linux", reason="only Linux enforces RLIMIT_AS")


def _fixture(tmp_path: Path) -> Path:
    """A public main with a task branch, the pattern file outside the repository."""
    root = scratch_repo(tmp_path / "clone")
    git(root, "update-ref", "refs/remotes/origin/main", "HEAD")
    git(root, "checkout", "-q", "-b", "task")
    patterns = tmp_path / "private-patterns"
    patterns.write_text(re.escape(PROBE) + "\n")
    patterns.chmod(0o600)
    return root


def _commit(root: Path, name: str, text: str, *extra: str) -> str:
    (root / name).write_text(text)
    git(root, "add", name)
    git(root, "commit", "-q", *extra)
    return git(root, "rev-parse", "--short", "HEAD").strip()


def _quality(
    root: Path, *args: str, patterns: bool = True, limit: Callable[[], None] | None = None
) -> subprocess.CompletedProcess[str]:
    env = {key: value for key, value in os.environ.items() if key != "SLOPMEISTER_PRIVATE_PATTERNS"}
    env["HOME"] = str(root.parent)
    if patterns:
        env["SLOPMEISTER_PRIVATE_PATTERNS"] = str(root.parent / "private-patterns")
    command = [str(ROOT / "bin/slopmeister"), "quality", "--root", str(root), *args]
    return subprocess.run(
        command, capture_output=True, text=True, check=False, env=env, preexec_fn=limit
    )


@pytest.mark.parametrize("where", ("message", "author", "added line"))
def test_range_names_the_commit_that_carries_a_term(tmp_path, where):
    root = _fixture(tmp_path)
    _commit(root, "clean.md", "clean\n", "-m", "Add a clean file")
    assert _quality(root).returncode == 0
    text = f"{PROBE}\n" if where == "added line" else "public\n"
    extra = ["-m", "Add notes", "-m", f"- {PROBE}"] if where == "message" else ["-m", "Add notes"]
    if where == "author":
        extra.append(f"--author={PROBE} <probe@example.invalid>")
    short = _commit(root, "notes.md", text, *extra)
    if where == "added line":
        # The tree check would find the term too, so only the range can name a removed one.
        short_removed = _commit(root, "notes.md", "public\n", "-m", "Remove the term")
        assert short_removed != short
    result = _quality(root)
    assert result.returncode != 0
    assert result.stdout.splitlines() == [f"commit:{short}: field identifier"]
    assert PROBE not in result.stdout + result.stderr


def test_range_reads_a_removed_note_git_shows_as_binary(tmp_path):
    root = _fixture(tmp_path)
    # A BOM-marked UTF-16 note, which Git prints as a binary file without its text.
    (root / "notes.md").write_bytes(f"public\n{PROBE}\n".encode("utf-16"))
    git(root, "add", "notes.md")
    git(root, "commit", "-q", "-m", "Add notes")
    short = git(root, "rev-parse", "--short", "HEAD").strip()
    _commit(root, "notes.md", "public\n", "-m", "Clean the notes")
    result = _quality(root)
    assert result.returncode != 0
    assert result.stdout.splitlines() == [f"commit:{short}: field identifier"]
    assert PROBE not in result.stdout + result.stderr


@pytest.mark.parametrize("kept", (True, False))
def test_range_names_the_merge_that_first_adds_a_binary_blob(tmp_path, kept):
    """Bug: a UTF-16 note that only a merge resolution adds crashed the check, or named the commit
    that later removed it."""
    root = _fixture(tmp_path)
    git(root, "checkout", "-q", "-b", "side")
    _commit(root, "side.md", "side\n", "-m", "Work on the side")
    git(root, "checkout", "-q", "task")
    _commit(root, "task.md", "task\n", "-m", "Work on the task")
    git(root, "merge", "-q", "--no-commit", "side")
    (root / "notes.md").write_bytes(f"public\n{PROBE}\n".encode("utf-16"))
    git(root, "add", "notes.md")
    git(root, "commit", "-q", "-m", "Merge the side work")
    merge = git(root, "rev-parse", "--short", "HEAD").strip()
    if not kept:
        git(root, "rm", "-q", "notes.md")
        git(root, "commit", "-q", "-m", "Remove the notes")
    result = _quality(root)
    assert result.returncode != 0
    assert f"commit:{merge}: field identifier" in result.stdout.splitlines(), result.stderr
    assert "Traceback" not in result.stderr
    assert PROBE not in result.stdout + result.stderr


def _limited(megabytes: int):
    return lambda: resource.setrlimit(resource.RLIMIT_AS, (megabytes * MIB,) * 2)


def _binary_files(root: Path, sizes: tuple[int, ...]) -> None:
    """Distinct binary files the branch adds and removes again, so only the range reads them."""
    names = [f"asset-{n}.bin" for n in range(len(sizes))]
    for n, (name, size) in enumerate(zip(names, sizes, strict=True)):
        with (root / name).open("wb") as stream:
            stream.write(bytes([n + 1]))
            stream.truncate(size * MIB)
    git(root, "add", *names)
    git(root, "commit", "-q", "-m", "Add assets")
    git(root, "rm", "-q", *names)
    git(root, "commit", "-q", "-m", "Remove assets")


@ADDRESS_LIMIT
def test_range_reads_binary_blobs_one_at_a_time(tmp_path):
    """Bug: the check held every object of the range at once, so a clean branch with a few large
    files crashed where each file alone fits."""
    root = _fixture(tmp_path)
    _binary_files(root, (30, 30, 30, 30))
    result = _quality(root, limit=_limited(192))
    assert result.returncode == 0, result.stderr


@ADDRESS_LIMIT
def test_range_refuses_one_object_beyond_memory_without_a_traceback(tmp_path):
    root = _fixture(tmp_path)
    _binary_files(root, (70,))
    result = _quality(root, limit=_limited(128))
    assert result.returncode != 0
    assert "cannot read one Git object in the available memory" in result.stderr
    assert "Traceback" not in result.stderr


def test_term_the_branch_removes_from_main_is_no_finding(tmp_path):
    root = _fixture(tmp_path)
    git(root, "checkout", "-q", "main")
    _commit(root, "old.md", f"{PROBE}\n", "-m", "Add an old file")
    git(root, "update-ref", "refs/remotes/origin/main", "HEAD")
    git(root, "checkout", "-q", "-B", "task")
    _commit(root, "old.md", "public\n", "-m", "Clean the old file")
    result = _quality(root)
    assert result.returncode == 0, result.stdout


def test_branch_name_and_pull_request_text_are_named_without_the_term(tmp_path):
    root = _fixture(tmp_path)
    git(root, "checkout", "-q", "-b", f"fix-{PROBE}")
    body = tmp_path / "body.md"
    body.write_text(f"Title\n\nFixes {PROBE}.\n")
    result = _quality(root, "--pr-text", str(body))
    assert result.returncode != 0
    assert result.stdout.splitlines() == ["branch: field identifier", "pr-text:3: field identifier"]
    assert PROBE not in result.stdout + result.stderr


def test_range_fails_closed_without_origin_main(tmp_path):
    root = _fixture(tmp_path)
    git(root, "update-ref", "-d", "refs/remotes/origin/main")
    result = _quality(root)
    assert result.returncode != 0 and "needs origin/main" in result.stderr
    assert "Traceback" not in result.stderr


@pytest.mark.parametrize("kind", ("missing", "directory", "no patterns", "unreadable"))
def test_unusable_pull_request_text_fails_closed(tmp_path, kind):
    if kind == "unreadable" and os.geteuid() == 0:
        pytest.skip("root reads a file without read permission")
    root = _fixture(tmp_path)
    body = tmp_path / "body.md"
    if kind == "directory":
        body.mkdir()
    elif kind in ("no patterns", "unreadable"):
        body.write_text(f"{PROBE}\n")
    if kind == "unreadable":
        body.chmod(0o000)
    result = _quality(root, "--pr-text", str(body), patterns=kind != "no patterns")
    assert result.returncode != 0 and "pull request text" in result.stderr
    assert PROBE not in result.stdout + result.stderr
    assert "Traceback" not in result.stderr
