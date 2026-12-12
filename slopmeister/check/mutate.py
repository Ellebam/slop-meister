"""Mutation testing on changed Python lines under slopmeister/ using mutmut in a temp copy."""

import argparse
import ast
from collections.abc import Mapping, Sequence
from dataclasses import dataclass, field
from fnmatch import fnmatchcase
import json
import os
from pathlib import Path
import re
import shutil
import signal
import subprocess
import tempfile
import time

from slopmeister.check import jobs, typecheck
from slopmeister.errors import EXIT_FAILURE, UsageError
from slopmeister.paths import ROOT

DEFAULT_TIMEOUT = 240
HUNK = re.compile(r"^@@ -\d+(?:,\d+)? \+(\d+)(?:,(\d+))? @@")
SHOW_HUNK = re.compile(r"^@@ -(\d+)(?:,(\d+))? \+\d+(?:,\d+)? @@")
SKIP_TOP = frozenset({".git", ".venv", ".slopmeister-tmp", ".slopmeister-repos", "mutants"})
MUTANT_LINE = re.compile(r"^\s*([^\s:]+):\s*(.+?)\s*$")
INTERRUPTS = (signal.SIGINT, signal.SIGTERM)


@dataclass(frozen=True)
class Target:
    path: str
    lines: frozenset[int]
    patterns: tuple[str, ...]
    func_starts: Mapping[str, int] = field(default_factory=dict)


@dataclass(frozen=True)
class RunOutcome:
    returncode: int
    output: str
    timed_out: bool


def parse_diff_lines(diff_text: str) -> dict[str, set[int]]:
    """Map changed relative paths under slopmeister/ to their added or modified 1-based lines."""
    changed: dict[str, set[int]] = {}
    current: str | None = None
    for line in diff_text.splitlines():
        if line.startswith("+++ b/"):
            rel = line.removeprefix("+++ b/")
            current = rel if rel.startswith("slopmeister/") and rel.endswith(".py") else None
            continue
        match = HUNK.match(line) if current else None
        if current and match and (count := int(match.group(2) or 1)) > 0:
            start = int(match.group(1))
            changed.setdefault(current, set()).update(range(start, start + count))
    return changed


def _module_prefix(relative: str) -> str:
    parts = Path(relative).with_suffix("").parts
    return ".".join(parts[:-1] if parts and parts[-1] == "__init__" else parts)


def _class_spans(node: ast.ClassDef, prefix: str) -> list[tuple[int, int, str]]:
    return [
        (
            m.decorator_list[0].lineno if m.decorator_list else m.lineno,
            m.end_lineno or m.lineno,
            f"{prefix}.x\u01c1{node.name}\u01c1{m.name}__mutmut_*",
        )
        for m in node.body
        if isinstance(m, ast.FunctionDef | ast.AsyncFunctionDef)
    ]


def _node_spans(tree: ast.AST, prefix: str) -> list[tuple[int, int, str]]:
    spans: list[tuple[int, int, str]] = []
    for node in getattr(tree, "body", ()):
        if isinstance(node, ast.FunctionDef | ast.AsyncFunctionDef):
            start = node.decorator_list[0].lineno if node.decorator_list else node.lineno
            spans.append(
                (start, node.end_lineno or node.lineno, f"{prefix}.x_{node.name}__mutmut_*")
            )
        elif isinstance(node, ast.ClassDef):
            spans.extend(_class_spans(node, prefix))
    return spans


def function_starts(source: str, relative: str, lines: set[int]) -> dict[str, int]:
    """Map mutmut mutant-name globs to their 1-based function start line (with decorators)."""
    tree = ast.parse(source)
    prefix = _module_prefix(relative)
    return {
        pattern: start
        for start, end, pattern in _node_spans(tree, prefix)
        if any(start <= line <= end for line in lines)
    }


def _explicit_lines(root: Path, explicit: Sequence[str]) -> dict[str, set[int]]:
    by_file: dict[str, set[int]] = {}
    for rel in explicit:
        if not (path := root / rel).is_file():
            raise UsageError(f"mutate: missing file {rel}")
        by_file[rel] = set(range(1, len(path.read_text().splitlines()) + 1))
    return by_file


def _git_nul_files(root: Path, *args: str) -> list[str]:
    result = typecheck._git(root, *args)
    if result.returncode != 0:
        raise UsageError(f"mutate: git {args[0]} failed: {result.stderr.strip()}")
    return [entry for entry in result.stdout.split("\0") if entry]


def _git_changed_lines(root: Path, base: str | None, env: Mapping[str, str]) -> dict[str, set[int]]:
    by_file: dict[str, set[int]] = {}
    resolved = typecheck.resolve_base(root, base, env)
    if resolved is not None:
        anchor = typecheck._merge_base(root, resolved)
        diff = typecheck._git(
            root, "diff", "--unified=0", "--diff-filter=AMR", anchor, "--", "slopmeister"
        )
        if diff.returncode != 0:
            raise UsageError(f"mutate: git diff failed: {diff.stderr.strip()}")
        by_file.update(parse_diff_lines(diff.stdout))
    for rel in _git_nul_files(
        root, "ls-files", "--others", "--exclude-standard", "-z", "--", "slopmeister"
    ):
        if rel.endswith(".py") and (root / rel).is_file():
            by_file[rel] = set(range(1, len((root / rel).read_text().splitlines()) + 1))
    return by_file


def changed_targets(
    root: Path, base: str | None, env: Mapping[str, str], explicit: Sequence[str] = ()
) -> list[Target]:
    """Changed files under slopmeister/ with their changed lines and enclosing function patterns."""
    by_file = _explicit_lines(root, explicit) if explicit else _git_changed_lines(root, base, env)
    targets: list[Target] = []
    for rel, lines in sorted(by_file.items()):
        if not lines or not (path := root / rel).is_file():
            continue
        if starts := function_starts(path.read_text(), rel, lines):
            by_prefix = {pat.removesuffix("__mutmut_*"): line for pat, line in starts.items()}
            targets.append(Target(rel, frozenset(lines), tuple(sorted(starts)), by_prefix))
    return targets


def mutated_lines_from_show(show_output: str) -> set[int]:
    """Extract 1-based original-file line numbers modified in a `mutmut show` diff."""
    lines: set[int] = set()
    current: int | None = None
    for raw in show_output.splitlines():
        if match := SHOW_HUNK.match(raw):
            current = int(match.group(1))
            continue
        if current is None or raw.startswith(("---", "+++")):
            continue
        if raw.startswith("-"):
            lines.add(current)
        if raw.startswith(("-", " ")):
            current += 1
    return lines


def parse_results(output: str, patterns: Sequence[str]) -> dict[str, list[str]]:
    """Group matching mutant names from `mutmut results` into killed, survived and unrun."""
    groups: dict[str, list[str]] = {"killed": [], "survived": [], "unrun": []}
    for line in output.splitlines():
        match = MUTANT_LINE.match(line)
        if not match or not any(fnmatchcase(match.group(1), p) for p in patterns):
            continue
        name, status = match.group(1), match.group(2).lower()
        bucket = status if status in ("killed", "survived") else "unrun"
        groups[bucket].append(name if bucket != "unrun" else f"{name}: {status}")
    return groups


def _copy_workspace(root: Path, dest: Path) -> None:
    for rel in _git_nul_files(root, "ls-files", "-co", "--exclude-standard", "-z"):
        parts = Path(rel).parts
        if not parts or parts[0] in SKIP_TOP:
            continue
        src = root / rel
        if src.is_symlink() or not src.is_file():
            continue
        target = dest / rel
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(src, target)


def _append_mutmut_config(dest: Path, targets: Sequence[Target], test_paths: Sequence[str]) -> None:
    pyproject = dest / "pyproject.toml"
    base_text = pyproject.read_text() if pyproject.exists() else ""
    only = ", ".join(f'"{t.path}"' for t in targets)
    tests = ", ".join(f'"{path}"' for path in test_paths)
    skip = SKIP_TOP | {"slopmeister"}
    also = ", ".join(f'"{e.name}"' for e in sorted(dest.iterdir()) if e.name not in skip)
    pytest_cfg = (
        ""
        if "[tool.pytest.ini_options]" in base_text
        else '\n[tool.pytest.ini_options]\npythonpath = ["."]\n'
    )
    block = (
        f'{pytest_cfg}\n[tool.mutmut]\nsource_paths = ["slopmeister"]\n'
        f"only_mutate = [{only}]\nalso_copy = [{also}]\n"
        f"pytest_add_cli_args_test_selection = [{tests}]\n"
        'pytest_add_cli_args = ["-p", "no:cacheprovider", "-q"]\n'
    )
    pyproject.write_text(base_text + block)


def _run_bounded(command: list[str], cwd: Path, deadline: float) -> RunOutcome:
    remaining = deadline - time.monotonic()
    if remaining <= 0:
        return RunOutcome(EXIT_FAILURE, "", timed_out=True)
    env = {k: v for k, v in os.environ.items() if k != "PYTHONPATH"}
    process = subprocess.Popen(
        command,
        cwd=cwd,
        env=env,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
        start_new_session=True,
    )

    def _interrupt(*_args: object) -> None:
        jobs.stop_group(process)
        raise KeyboardInterrupt

    previous = {sig: signal.signal(sig, _interrupt) for sig in INTERRUPTS}
    try:
        output, _ = process.communicate(timeout=remaining)
        return RunOutcome(process.returncode, output, timed_out=False)
    except subprocess.TimeoutExpired:
        jobs.stop_group(process)
        return RunOutcome(EXIT_FAILURE, process.communicate()[0], timed_out=True)
    finally:
        for sig, handler in previous.items():
            signal.signal(sig, handler)
        if process.poll() is None:
            jobs.stop_group(process)


def survivor_file_lines(name: str, show_output: str, target: Target) -> set[int]:
    """Convert `mutmut show`'s function-relative diff lines to 1-based file line numbers."""
    start = target.func_starts.get(name.rsplit("__mutmut_", 1)[0], 1)
    return {start + rel - 1 for rel in mutated_lines_from_show(show_output)}


def _meta_spans(work: Path, rel: str) -> dict[str, set[int]]:
    meta = work / "mutants" / f"{rel}.meta"
    raw = json.loads(meta.read_text()).get("source_span_by_key", {}) if meta.is_file() else {}
    return {
        k: set(range(v[0], v[2] + 1))
        for k, v in raw.items()
        if isinstance(v, list) and len(v) >= 3 and v[0] <= v[2]
    }


def _filter_survivors(
    mutmut_bin: str,
    work: Path,
    survivors: Sequence[str],
    targets: Sequence[Target],
    deadline: float,
) -> tuple[list[tuple[str, str, int, str]], list[str]]:
    by_prefix = {_module_prefix(t.path): t for t in targets}
    spans = {t.path: _meta_spans(work, t.path) for t in targets}
    kept: list[tuple[str, str, int, str]] = []
    errors: list[str] = []
    for name in survivors:
        target = by_prefix.get(name.rsplit(".", 1)[0])
        if target is None:
            errors.append(f"{name}: cannot map survivor to target module")
            continue
        meta_lines = spans[target.path].get(name)
        if meta_lines and not (meta_lines & target.lines):
            continue
        shown = _run_bounded([mutmut_bin, "show", name], work, deadline)
        if shown.timed_out or shown.returncode != 0:
            detail = "timed out" if shown.timed_out else f"show exited {shown.returncode}"
            errors.append(f"{name}: {detail}")
            continue
        hit_lines = meta_lines or survivor_file_lines(name, shown.output, target)
        if not hit_lines:
            errors.append(f"{name}: could not parse diff lines from mutmut show")
        elif overlap := hit_lines & target.lines:
            kept.append((name, target.path, min(overlap), shown.output.strip()))
    return kept, errors


def _mutmut_executable(root: Path, mutmut_bin: Path | None) -> str:
    if mutmut_bin is not None:
        return str(mutmut_bin)
    local = root / ".venv" / "bin" / "mutmut"
    candidate = local if local.is_file() else ROOT / ".venv" / "bin" / "mutmut"
    if not candidate.is_file():
        raise UsageError(f"mutate: missing {candidate}; run `task tools` first")
    return str(candidate)


def _work_dir(root: Path) -> Path:
    default = Path(tempfile.gettempdir()).resolve()
    parent = Path("/tmp") if default.is_relative_to(root) or default.is_relative_to(ROOT) else None
    work = Path(tempfile.mkdtemp(prefix="slopmeister-mutate-", dir=parent))
    os.chmod(work, 0o700)
    return work


def _raise_interrupt(*_args: object) -> None:
    raise KeyboardInterrupt


def run_mutate(
    root: Path,
    targets: Sequence[Target],
    test_paths: Sequence[str],
    timeout: int = DEFAULT_TIMEOUT,
    mutmut_bin: Path | None = None,
) -> int:
    """Run mutmut on `targets` inside a mode-0700 temp copy and report changed-line survivors."""
    if not targets:
        print("mutate: 0 changed Python functions under slopmeister/ (skipped)")
        return 0
    executable = _mutmut_executable(root, mutmut_bin)
    patterns = [pattern for target in targets for pattern in target.patterns]
    deadline = time.monotonic() + timeout
    previous_term = signal.signal(signal.SIGTERM, _raise_interrupt)
    work = _work_dir(root)
    try:
        _copy_workspace(root, work)
        _append_mutmut_config(work, targets, test_paths)
        outcome = _run_bounded([executable, "run", *patterns], work, deadline)
        res = _run_bounded([executable, "results", "--all", "true"], work, deadline)
        groups = parse_results(res.output, patterns)
        survivors, errors = _filter_survivors(
            executable, work, groups["survived"], targets, deadline
        )
        if res.timed_out or res.returncode != 0:
            detail = "timed out" if res.timed_out else f"exited {res.returncode}"
            errors.append(f"mutmut results {detail}")
        elif not outcome.timed_out and outcome.returncode == 0 and not any(groups.values()):
            errors.append("no mutants matched target patterns")
        return _report(targets, groups, survivors, outcome, errors)
    finally:
        shutil.rmtree(work, ignore_errors=True)
        signal.signal(signal.SIGTERM, previous_term)


def _report(
    targets: Sequence[Target],
    groups: dict[str, list[str]],
    survivors: Sequence[tuple[str, str, int, str]],
    outcome: RunOutcome,
    errors: Sequence[str] = (),
) -> int:
    print(
        f"mutate: {len(targets)} file(s), killed={len(groups['killed'])}, "
        f"survived_on_changed_lines={len(survivors)}, unrun={len(groups['unrun'])}"
    )
    for name, rel, line, diff in survivors:
        print(f"SURVIVED {name} at {rel}:{line}\n{diff}")
    if outcome.timed_out:
        print("mutate: timed out with unrun mutants; narrow with --file or raise --timeout")
    for item in groups["unrun"][:20]:
        print(f"UNRUN {item}")
    for err in errors[:20]:
        print(f"ERROR {err}")
    if survivors:
        print(
            "mutate: strengthen a test to assert the behavior at each file:line above, "
            "then rerun bin/slopmeister mutate"
        )
    failed = bool(
        outcome.timed_out or outcome.returncode != 0 or groups["unrun"] or survivors or errors
    )
    if failed and outcome.returncode != 0 and outcome.output.strip():
        print(outcome.output.strip()[-1000:])
    return EXIT_FAILURE if failed else 0


def main(argv: Sequence[str]) -> int:
    parser = argparse.ArgumentParser(prog="slopmeister mutate")
    parser.add_argument("--root", type=Path, default=ROOT)
    parser.add_argument("--base", default=None)
    parser.add_argument("--file", action="append", default=[], dest="files")
    parser.add_argument("--tests", action="append", default=[])
    parser.add_argument("--timeout", type=int, default=DEFAULT_TIMEOUT)
    args = parser.parse_args(argv)
    if args.timeout < 1:
        raise UsageError("--timeout must be positive")
    root = args.root.resolve()
    targets = changed_targets(root, args.base, os.environ, args.files)
    return run_mutate(root, targets, args.tests or ["tests/unit"], timeout=args.timeout)
