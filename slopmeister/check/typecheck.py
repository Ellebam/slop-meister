"""Strict type check (ty) on changed Python files, ratcheting the repository cleanly."""

import argparse
from collections.abc import Mapping, Sequence
import os
from pathlib import Path
import subprocess
import sys

from slopmeister.errors import UsageError
from slopmeister.paths import ROOT

INCLUDED_ROOTS = ("slopmeister/", "tests/")
EXCLUDED_PREFIXES = ("tests/data/",)
ZERO_SHA = "0" * 40
PLATFORMS = ("linux", "darwin")


def _git(root: Path, *args: str) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        ["git", "-C", str(root), *args],
        capture_output=True,
        text=True,
        check=False,
    )


def _ref_exists(root: Path, ref: str) -> bool:
    return _git(root, "rev-parse", "--verify", "--quiet", ref).returncode == 0


def resolve_base(root: Path, explicit: str | None, env: Mapping[str, str]) -> str | None:
    """Base ref for changed-file discovery: explicit flag, CI PR/push ref, or local main."""
    if explicit:
        return explicit
    if base := env.get("GITHUB_BASE_REF", "").strip():
        return f"origin/{base}"
    if env.get("GITHUB_EVENT_NAME") == "push":
        before = env.get("GITHUB_EVENT_BEFORE", "").strip()
        if before and before != ZERO_SHA:
            return before
    return next((ref for ref in ("origin/main", "main") if _ref_exists(root, ref)), None)


def _is_target(relative: str) -> bool:
    return (
        relative.endswith(".py")
        and relative.startswith(INCLUDED_ROOTS)
        and not relative.startswith(EXCLUDED_PREFIXES)
    )


def _merge_base(root: Path, base: str) -> str:
    result = _git(root, "merge-base", base, "HEAD")
    if result.returncode != 0 or not result.stdout.strip():
        detail = result.stderr.strip() or f"cannot resolve merge-base against {base}"
        raise UsageError(f"typecheck: {detail}")
    return result.stdout.strip()


def changed_files(root: Path, base: str | None, env: Mapping[str, str]) -> list[str]:
    """Changed existing Python files under slopmeister/ and tests/ (excluding tests/data/)."""
    found: set[str] = set()
    resolved = resolve_base(root, base, env)
    if resolved is None and env.get("GITHUB_ACTIONS"):
        raise UsageError("typecheck: cannot resolve base ref in CI")
    if resolved is not None:
        anchor = _merge_base(root, resolved)
        diff = _git(root, "diff", "--name-only", "-z", "--diff-filter=ACMR", anchor)
        if diff.returncode != 0:
            raise UsageError(f"typecheck: git diff failed: {diff.stderr.strip()}")
        found.update(entry for entry in diff.stdout.split("\0") if entry)
    untracked = _git(root, "ls-files", "--others", "--exclude-standard", "-z")
    if untracked.returncode != 0:
        raise UsageError(f"typecheck: git ls-files failed: {untracked.stderr.strip()}")
    found.update(entry for entry in untracked.stdout.split("\0") if entry)
    return sorted(path for path in found if _is_target(path) and (root / path).is_file())


def run_typecheck(root: Path, files: Sequence[str], ty_bin: Path | None = None) -> int:
    """Run strict ty on explicit files across Linux and Darwin; never invoke ty with zero paths."""
    if not files:
        print("typecheck: 0 changed Python files (skipped)")
        return 0
    print(f"typecheck: checking {len(files)} changed Python file(s)", flush=True)
    executable = str(ty_bin or root / ".venv" / "bin" / "ty")
    first_failure = 0
    for platform in PLATFORMS:
        command = [
            executable,
            "check",
            "--error-on-warning",
            "--output-format",
            "concise",
            "--python-platform",
            platform,
            "--python",
            str(root / ".venv"),
            "--",
            *files,
        ]
        code = subprocess.run(command, cwd=root, check=False).returncode
        first_failure = first_failure or code
    if first_failure != 0:
        print(
            "typecheck: fix each file:line error above, then rerun "
            ".venv/bin/python -m slopmeister.check.typecheck <file>"
        )
    return first_failure


def main(argv: Sequence[str] | None = None) -> int:
    parser = argparse.ArgumentParser(prog="slopmeister-typecheck")
    parser.add_argument("--root", type=Path, default=ROOT)
    parser.add_argument("--base", default=None)
    parser.add_argument("files", nargs="*")
    args = parser.parse_args(argv)
    root = args.root.resolve()
    files = list(args.files) if args.files else changed_files(root, args.base, os.environ)
    return run_typecheck(root, files)


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except UsageError as error:
        sys.stderr.write(f"{error}\n")
        raise SystemExit(error.exit_code) from None
