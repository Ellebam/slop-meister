"""Changed-file base resolution, filtering and empty-diff guard for ty typecheck."""

from pathlib import Path
import subprocess

import pytest

from slopmeister.check import typecheck
from slopmeister.errors import UsageError


def _completed(
    returncode: int = 0, stdout: str = "", stderr: str = ""
) -> subprocess.CompletedProcess[str]:
    return subprocess.CompletedProcess(
        args=["git"], returncode=returncode, stdout=stdout, stderr=stderr
    )


def test_resolve_base_prefers_explicit_then_pr_then_push_then_local(
    tmp_path: Path, monkeypatch
) -> None:
    monkeypatch.setattr(typecheck, "_ref_exists", lambda _root, ref: ref == "origin/main")
    assert typecheck.resolve_base(tmp_path, "custom", {"GITHUB_BASE_REF": "release"}) == "custom"
    assert (
        typecheck.resolve_base(tmp_path, None, {"GITHUB_BASE_REF": "release"}) == "origin/release"
    )
    push_env = {"GITHUB_EVENT_NAME": "push", "GITHUB_EVENT_BEFORE": "a" * 40}
    assert typecheck.resolve_base(tmp_path, None, push_env) == "a" * 40
    zero_push = {"GITHUB_EVENT_NAME": "push", "GITHUB_EVENT_BEFORE": "0" * 40}
    assert typecheck.resolve_base(tmp_path, None, zero_push) == "origin/main"
    assert typecheck.resolve_base(tmp_path, None, {}) == "origin/main"


def test_changed_files_filters_to_existing_package_and_test_python_files(
    tmp_path: Path, monkeypatch
) -> None:
    for rel in (
        "slopmeister/a.py",
        "tests/unit/test_a.py",
        "tests/data/fixture.py",
        "docs/readme.md",
        "slopmeister/untracked.py",
    ):
        target = tmp_path / rel
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text("x = 1\n")

    def fake_git(_root: Path, *args: str) -> subprocess.CompletedProcess[str]:
        if args[:2] == ("merge-base", "origin/main"):
            return _completed(0, "deadbeef\n")
        if args[0] == "diff":
            assert "-z" in args
            return _completed(
                0,
                "\0".join(
                    (
                        "slopmeister/a.py",
                        "slopmeister/deleted.py",
                        "tests/unit/test_a.py",
                        "tests/data/fixture.py",
                        "docs/readme.md",
                    )
                )
                + "\0",
            )
        if args[0] == "ls-files":
            assert "-z" in args
            return _completed(0, "slopmeister/untracked.py\0notes.txt\0")
        return _completed(0)

    monkeypatch.setattr(typecheck, "_git", fake_git)
    files = typecheck.changed_files(tmp_path, "origin/main", {})
    assert files == ["slopmeister/a.py", "slopmeister/untracked.py", "tests/unit/test_a.py"]


def test_empty_diff_skips_without_invoking_ty(tmp_path: Path, monkeypatch, capsys) -> None:
    """Running ty with zero path arguments checks the whole repo (281 pre-existing errors)."""
    called: list[object] = []
    monkeypatch.setattr(typecheck.subprocess, "run", lambda *a, **kw: called.append((a, kw)))
    assert typecheck.run_typecheck(tmp_path, []) == 0
    assert called == []
    assert "0 changed Python files (skipped)" in capsys.readouterr().out


@pytest.mark.parametrize("codes", [(0, 1, 1), (2, 0, 2), (0, 0, 0)])
def test_run_typecheck_passes_strict_flags_and_prints_count(
    tmp_path: Path, monkeypatch, capsys, codes: tuple[int, int, int]
) -> None:
    linux_rc, darwin_rc, expected_rc = codes
    seen: list[list[str]] = []

    def fake_run(cmd: list[str], **_kwargs: object) -> subprocess.CompletedProcess[str]:
        seen.append(cmd)
        return _completed(darwin_rc if "darwin" in cmd else linux_rc)

    monkeypatch.setattr(typecheck.subprocess, "run", fake_run)
    rc = typecheck.run_typecheck(tmp_path, ["slopmeister/a.py", "slopmeister/b.py"])
    assert rc == expected_rc
    out = capsys.readouterr().out
    assert "checking 2 changed Python file(s)" in out
    assert ("fix each file:line error above" in out) is (expected_rc != 0)
    assert seen == [
        [
            str(tmp_path / ".venv/bin/ty"),
            "check",
            "--error-on-warning",
            "--output-format",
            "concise",
            "--python-platform",
            platform,
            "--python",
            str(tmp_path / ".venv"),
            "--",
            "slopmeister/a.py",
            "slopmeister/b.py",
        ]
        for platform in ("linux", "darwin")
    ]


def test_missing_merge_base_raises_usage_error(tmp_path: Path, monkeypatch) -> None:
    monkeypatch.setattr(
        typecheck, "_git", lambda *_a: _completed(1, "", "fatal: Not a valid object name")
    )
    with pytest.raises(UsageError, match="Not a valid object name"):
        typecheck.changed_files(tmp_path, "origin/main", {})


def test_ci_unresolved_base_fails_closed(tmp_path: Path, monkeypatch) -> None:
    monkeypatch.setattr(typecheck, "_ref_exists", lambda *_a: False)
    with pytest.raises(UsageError, match="cannot resolve base ref in CI"):
        typecheck.changed_files(tmp_path, None, {"GITHUB_ACTIONS": "true"})


def test_ls_files_failure_raises_usage_error(tmp_path: Path, monkeypatch) -> None:
    monkeypatch.setattr(typecheck, "_ref_exists", lambda *_a: False)
    monkeypatch.setattr(typecheck, "_git", lambda *_a: _completed(1, "", "fatal: not a git repo"))
    with pytest.raises(UsageError, match="git ls-files failed"):
        typecheck.changed_files(tmp_path, None, {})
