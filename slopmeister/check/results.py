"""Report files, failure-first console lines, bounded excerpts, and redacted CI outputs."""

from collections.abc import Mapping, Sequence
import json
from pathlib import Path
import re
import shlex
import shutil
from typing import TextIO

from slopmeister.check import diagnostics
from slopmeister.check.diagnostics import (
    FailureItem,
    escape_gha_data,
    escape_gha_property,
    neutralize_line,
)
from slopmeister.paths import ROOT
from slopmeister.review.redact import redact, sanitize_text

FAILURE_LINES = 100
FAILURE_BYTES = 32 * 1024
MAX_CI_ANNOTATIONS = 10
MAX_DIFF_LINE_CHARS = 400
FIX_HINTS: dict[str, str] = {
    "ruff": "fix lint errors at file:line above, or run .venv/bin/ruff check --fix .",
    "format": "run .venv/bin/ruff format . to match repository formatting",
    "typecheck": (
        "fix type errors at file:line above, then rerun "
        ".venv/bin/python -m slopmeister.check.typecheck <file>"
    ),
    "vulture": (
        "delete unused code at file:line above, or list stdlib hooks in [tool.vulture].ignore_names"
    ),
    "shellcheck": "fix each shellcheck warning at file:line above and rerun shellcheck",
    "quality": (
        "fix each budget, import, identifier or style violation at file:line above "
        "and rerun bin/slopmeister quality"
    ),
    "render": "run bin/slopmeister render and stage the regenerated dist/ files",
    "pytest-unit": "rerun the failing node with .venv/bin/python -m pytest -q <nodeid>",
    "pytest-integration": "rerun the failing node with .venv/bin/python -m pytest -q <nodeid>",
    "pytest-native": "rerun the failing node with .venv/bin/python -m pytest -q <nodeid>",
    "drift": "inspect bin/slopmeister workstation drift and reconcile installed or delivered files",
    "mutate": (
        "add a test assertion for each surviving mutant at file:line above "
        "and rerun bin/slopmeister mutate"
    ),
}


def _fix_hint(check_id: str, items: Sequence[FailureItem]) -> str | None:
    if any(item.target == "missing-venv" for item in items):
        return "run `task tools` to create or sync .venv"
    if check_id.startswith("pytest-") and items and "::" in items[0].target:
        raw = items[0].target
        clean = neutralize_line(raw)
        if clean != raw and "[" in clean:
            clean = clean.split("[", 1)[0]
        return f"rerun with .venv/bin/python -m pytest -q {shlex.quote(clean)}"
    if check_id == "typecheck" and items and items[0].file:
        path = shlex.quote(neutralize_line(items[0].file))
        return (
            "fix type errors at file:line above, then rerun "
            f".venv/bin/python -m slopmeister.check.typecheck {path}"
        )
    return FIX_HINTS.get(check_id)


def _redact_diff(diff: Sequence[str]) -> list[str]:
    if not diff:
        return []
    redacted_block = redact("\n".join(diff))
    return [neutralize_line(line) for line in redacted_block.splitlines()]


def _format_item_lines(index: int, item: FailureItem) -> list[str]:
    loc = neutralize_line(item.location())
    target = neutralize_line(item.target)
    parts = [f"  {index}. {loc}"]
    if target and target != loc:
        parts.append(target)
    if item.regression:
        parts.append(f"[{neutralize_line(item.regression)}]")
    suffix = f" (+{item.similar} similar)" if item.similar else ""
    parts.append(f"{neutralize_line(item.message)}{suffix}")
    lines = ["  ".join(parts)]
    for clean in _redact_diff(item.diff):
        if len(clean) > MAX_DIFF_LINE_CHARS:
            clean = clean[: MAX_DIFF_LINE_CHARS - 3] + "..."
        lines.append("     | " + clean)
    return lines


def _bound_lines(lines: list[str]) -> tuple[list[str], bool]:
    kept: list[str] = []
    used = 0
    for line in lines:
        size = len(line.encode()) + 1
        if len(kept) >= FAILURE_LINES or used + size > FAILURE_BYTES:
            return kept, True
        kept.append(line)
        used += size
    return kept, False


def _failed_block(row: dict, items: Sequence[FailureItem]) -> list[str]:
    count_label = f" ({len(items)} shown)" if items else ""
    header = f"FAIL {row['id']} {row['elapsed_seconds']:.1f}s{count_label}"
    body: list[str] = []
    for idx, item in enumerate(items, 1):
        body.extend(_format_item_lines(idx, item))
    bounded, truncated = _bound_lines(body)
    lines = [header, *bounded]
    if truncated:
        lines.append("  ... truncated; complete log retained with the check report")
    if hint := _fix_hint(row["id"], items):
        lines.append("  fix: " + hint)
    lines.append("  log: " + row["log"])
    return lines


def console_lines(
    result: dict,
    *,
    terminal: bool,
    failures: Sequence[FailureItem] | None = None,
    root: Path | None = None,
) -> list[str]:
    """Render failure-first console output for both terminal and non-terminal runs."""
    _ = terminal
    rows = result["results"]
    failed_rows = [row for row in rows if row["returncode"] != 0]
    passed_rows = [row for row in rows if row["returncode"] == 0]
    if not failed_rows:
        summary = ", ".join(f"{r['id']} {r['elapsed_seconds']:.1f}s" for r in passed_rows)
        return [f"PASS ({len(passed_rows)}): {summary}"]
    parsed = (
        list(failures)
        if failures is not None
        else diagnostics.extract_failures(result, root or ROOT)
    )
    by_check: dict[str, list[FailureItem]] = {}
    for item in parsed:
        by_check.setdefault(item.check_id, []).append(item)
    lines: list[str] = []
    for row in failed_rows:
        lines.extend(_failed_block(row, by_check.get(row["id"], ())))
    if passed_rows:
        names = ", ".join(row["id"] for row in passed_rows)
        lines.append(f"PASS ({len(passed_rows)}): {names}")
    return lines


def gha_annotations(failures: Sequence[FailureItem]) -> list[str]:
    """Build redacted, workflow-escaped GitHub Actions `::error` annotations."""
    lines: list[str] = []
    for item in failures[:MAX_CI_ANNOTATIONS]:
        reg = f" [{item.regression}]" if item.regression else ""
        title = escape_gha_property(f"{item.check_id}: {item.target}{reg}")
        props = []
        if item.file:
            props.append(f"file={escape_gha_property(item.file)}")
            if item.line:
                props.append(f"line={item.line}")
        props.append(f"title={title}")
        body_parts = [item.message, *item.diff[:3]]
        body = escape_gha_data("\n".join(part for part in body_parts if part))
        lines.append(f"::error {','.join(props)}::{body}")
    return lines


def step_summary_markdown(result: dict, failures: Sequence[FailureItem]) -> str:
    """Build a compact redacted Markdown summary for `$GITHUB_STEP_SUMMARY`."""
    if not failures:
        return ""
    lines = [
        f"### Check failures ({len(failures)} shown, {result.get('elapsed_seconds', 0.0):.1f}s)",
        "",
        "| Check | Location | Target | Regression | Cause |",
        "|---|---|---|---|---|",
    ]
    for item in failures:
        loc = sanitize_text(neutralize_line(item.location()))
        target = sanitize_text(neutralize_line(item.target))
        reg = sanitize_text(neutralize_line(item.regression or "-"))
        cause = sanitize_text(neutralize_line(item.message))
        lines.append(f"| {sanitize_text(item.check_id)} | `{loc}` | `{target}` | {reg} | {cause} |")
    diffs = [
        f"{neutralize_line(item.location())} ({neutralize_line(item.target)}):\n"
        + "\n".join("  " + line for line in _redact_diff(item.diff))
        for item in failures
        if item.diff
    ]
    if diffs:
        joined = "\n".join(diffs[:5])
        ticks = max((len(match) for match in re.findall(r"`+", joined)), default=0)
        fence = "`" * max(3, ticks + 1)
        lines.extend(["", f"{fence}text", joined, fence])
    return "\n".join(lines) + "\n"


def emit_ci_outputs(
    result: dict,
    failures: Sequence[FailureItem],
    env: Mapping[str, str],
    stream: TextIO,
) -> None:
    """Emit GitHub Actions annotations and step summary when running in CI."""
    if not failures:
        return
    if env.get("GITHUB_ACTIONS") == "true":
        for line in gha_annotations(failures):
            print(line, file=stream)
    if summary_path := env.get("GITHUB_STEP_SUMMARY", "").strip():
        summary = step_summary_markdown(result, failures)
        with Path(summary_path).open("a", encoding="utf-8") as handle:
            handle.write(summary)


def finish(result: dict, evidence: tuple[Path, Path], keep: bool) -> str:
    """Write or discard the evidence, report and logs, and return the one-line gate verdict."""
    report, logs = evidence
    if keep:
        report.parent.mkdir(parents=True, exist_ok=True)
        report.write_text(json.dumps(result, indent=2) + "\n")
    else:
        shutil.rmtree(logs)
    detail = f"; report: {report}" if keep else ""
    verdict = "PASS" if result["passed"] else "FAIL"
    return f"{verdict} complete gate {result['elapsed_seconds']:.1f}s{detail}"
