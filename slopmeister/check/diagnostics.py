"""Parse check logs into compact, redacted, failure-first diagnostics."""

from collections.abc import Sequence
from dataclasses import dataclass, replace
from pathlib import Path
import re

from slopmeister.check import pytest_parse
from slopmeister.check.jobs import EXIT_TIMEOUT, EXIT_UNSTARTED
from slopmeister.review.redact import redact

MAX_ITEMS_PER_CHECK = 8
MAX_DIFF_LINES = 10
MAX_MESSAGE_CHARS = 240
MAX_LOG_READ_BYTES = 512 * 1024

_FILE_LINE_COL = re.compile(r"^([^:\s]+):(\d+):\d+:\s*(.+)$")
_FILE_LINE = re.compile(r"^([^:\s]+):(\d+):\s*(.+)$")
_RUFF_CONCISE = re.compile(r"^([^:\s]+):(\d+):\d+:\s+([A-Z]+\d+)\s+(?:\[\*\]\s+)?(.+)$")
_RUFF_ARROW = re.compile(r"^\s*-->\s+([^:\s]+):(\d+):\d+")
_TY_CONCISE = re.compile(r"^([^:\s]+):(\d+):\d+:\s+(?:error|warning)\[([^\]]+)\]\s+(.+)$")
_SHELLCHECK_GCC = re.compile(
    r"^([^:\s]+):(\d+):\d+:\s+(?:error|warning|note):\s+(.+?)\s+\[(SC\d+)\]$"
)
_MUTATE_SURVIVED = re.compile(r"^SURVIVED (\S+) at ([^:\s]+):(\d+)$")
_VENV_MISSING = re.compile(r"No such file or directory: ['\"].*/\.venv/")
_ANSI_ESCAPE = re.compile(r"\x1b\[[0-9;]*[A-Za-z]")


@dataclass(frozen=True)
class FailureItem:
    check_id: str
    target: str
    file: str | None
    line: int | None
    message: str
    diff: tuple[str, ...] = ()
    regression: str = ""
    similar: int = 0

    def location(self) -> str:
        if self.file and self.line:
            return f"{self.file}:{self.line}"
        return self.file or self.target

    def to_dict(self) -> dict[str, object]:
        return {
            "check_id": self.check_id,
            "target": self.target,
            "file": self.file,
            "line": self.line,
            "message": self.message,
            "diff": list(self.diff),
            "regression": self.regression,
            "similar": self.similar,
        }


def neutralize_line(line: str) -> str:
    """Redact secrets and neutralize GitHub Actions workflow commands in one log line."""
    no_ansi = _ANSI_ESCAPE.sub("", line)
    clean = redact(no_ansi).replace("\r", " ").replace("\n", " ").replace("##[", "## [")
    if clean.lstrip().startswith("::"):
        idx = clean.find("::")
        clean = clean[:idx] + ": :" + clean[idx + 2 :]
    return clean


def escape_gha_property(value: str) -> str:
    clean = redact(value)
    for src, dst in (("%", "%25"), ("\r", "%0D"), ("\n", "%0A"), (":", "%3A"), (",", "%2C")):
        clean = clean.replace(src, dst)
    return clean


def escape_gha_data(value: str) -> str:
    clean = redact(value)
    for src, dst in (("%", "%25"), ("\r", "%0D"), ("\n", "%0A")):
        clean = clean.replace(src, dst)
    return clean


def normalize_path(raw: str | None, root: Path) -> str | None:
    cleaned = (raw or "").strip().strip("'\"")
    if not cleaned:
        return None
    candidate = Path(cleaned)
    if candidate.is_absolute():
        try:
            return candidate.resolve().relative_to(root.resolve()).as_posix()
        except ValueError:
            return None
    normalized = candidate.as_posix()
    while normalized.startswith("./"):
        normalized = normalized[2:]
    return None if not normalized or ".." in candidate.parts else normalized


def _clip(text: str, limit: int = MAX_MESSAGE_CHARS) -> str:
    clean = neutralize_line(text).strip()
    return clean if len(clean) <= limit else clean[: limit - 3] + "..."


def _read_log_edges(path: Path) -> tuple[str, str]:
    size = path.stat().st_size
    if size <= MAX_LOG_READ_BYTES * 2:
        text = redact(path.read_bytes().decode(errors="replace"))
        return text, text
    with path.open("rb") as stream:
        head = redact(stream.read(MAX_LOG_READ_BYTES).decode(errors="replace"))
        stream.seek(max(0, size - MAX_LOG_READ_BYTES))
        tail = redact(stream.read(MAX_LOG_READ_BYTES).decode(errors="replace"))
    return head, tail


def _infra_failure(check_id: str, returncode: int, text: str) -> list[FailureItem]:
    if _VENV_MISSING.search(text):
        msg = "missing .venv tool; run `task tools` to sync .venv"
        return [FailureItem(check_id, "missing-venv", None, None, msg)]
    if returncode == EXIT_TIMEOUT:
        tail = tuple(neutralize_line(ln) for ln in text.splitlines()[-6:] if ln.strip())
        return [FailureItem(check_id, "timeout", None, None, "check exceeded timeout", tail)]
    cleanup = next(
        (ln for ln in reversed(text.splitlines()) if ln.startswith("cleanup failed: ")), None
    )
    if cleanup is not None:
        return [FailureItem(check_id, "cleanup", None, None, _clip(cleanup))]
    first = next((ln for ln in text.splitlines() if ln.strip()), "check did not start")
    unstarted = [FailureItem(check_id, "unstarted", None, None, _clip(first))]
    return unstarted if returncode == EXIT_UNSTARTED else []


def _dedupe_items(items: list[FailureItem]) -> list[FailureItem]:
    grouped: list[FailureItem] = []
    by_key: dict[tuple[str | None, int | None, str], int] = {}
    for item in items:
        key = (item.file, item.line, item.message)
        if key in by_key:
            pos = by_key[key]
            grouped[pos] = replace(grouped[pos], similar=grouped[pos].similar + 1)
            continue
        by_key[key] = len(grouped)
        grouped.append(item)
    return grouped


def _parse_pytest(check_id: str, head: str, tail: str, root: Path) -> list[FailureItem]:
    raw = pytest_parse.parse_pytest_log(
        head, tail, root, normalize=normalize_path, max_diff=MAX_DIFF_LINES
    )
    items = [
        FailureItem(
            check_id,
            entry.target,
            entry.file,
            entry.line,
            _clip(entry.message),
            tuple(neutralize_line(line) for line in entry.diff),
        )
        for entry in raw
    ]
    return _dedupe_items(items)[:MAX_ITEMS_PER_CHECK]


def _parse_ruff(head: str, root: Path) -> list[FailureItem]:
    items: list[FailureItem] = []
    pending = ""
    for line in head.splitlines():
        if match := _RUFF_CONCISE.match(line):
            rel = normalize_path(match.group(1), root)
            items.append(
                FailureItem("ruff", match.group(3), rel, int(match.group(2)), _clip(match.group(4)))
            )
            continue
        if arrow := _RUFF_ARROW.match(line):
            rel = normalize_path(arrow.group(1), root)
            items.append(
                FailureItem("ruff", "ruff", rel, int(arrow.group(2)), _clip(pending or line))
            )
            pending = ""
        elif re.match(r"^[A-Z]+\d+\s+", line):
            pending = line.strip()
    return items[:MAX_ITEMS_PER_CHECK]


def _parse_format(head: str, root: Path) -> list[FailureItem]:
    items: list[FailureItem] = []
    for line in head.splitlines():
        if line.startswith("Would reformat:"):
            rel = normalize_path(line.partition(":")[2], root)
            items.append(FailureItem("format", "format", rel, 1, "file would be reformatted"))
        elif arrow := _RUFF_ARROW.match(line):
            rel = normalize_path(arrow.group(1), root)
            items.append(
                FailureItem(
                    "format", "format", rel, int(arrow.group(2)), "file would be reformatted"
                )
            )
    return _dedupe_items(items)[:MAX_ITEMS_PER_CHECK]


def _parse_typecheck(head: str, root: Path) -> list[FailureItem]:
    items = [
        FailureItem(
            "typecheck",
            m.group(3),
            normalize_path(m.group(1), root),
            int(m.group(2)),
            _clip(m.group(4)),
        )
        for line in head.splitlines()
        if (m := _TY_CONCISE.match(line))
    ]
    return items[:MAX_ITEMS_PER_CHECK]


def _parse_line_oriented(check_id: str, head: str, root: Path) -> list[FailureItem]:
    items: list[FailureItem] = []
    for line in head.splitlines():
        stripped = line.strip()
        if not stripped or stripped.startswith(("Found ", "[*] ", "quality: ok")):
            continue
        if check_id == "shellcheck" and (sc := _SHELLCHECK_GCC.match(stripped)):
            rel = normalize_path(sc.group(1), root)
            items.append(
                FailureItem(check_id, sc.group(4), rel, int(sc.group(2)), _clip(sc.group(3)))
            )
        elif match := _FILE_LINE_COL.match(stripped) or _FILE_LINE.match(stripped):
            rel = normalize_path(match.group(1), root)
            items.append(
                FailureItem(check_id, check_id, rel, int(match.group(2)), _clip(match.group(3)))
            )
    return items[:MAX_ITEMS_PER_CHECK]


def _collect_mutate_diff(lines: Sequence[str], start: int) -> tuple[tuple[str, ...], int]:
    diff: list[str] = []
    idx = start
    while idx < len(lines) and not lines[idx].startswith(
        ("SURVIVED ", "UNRUN ", "ERROR ", "mutate:")
    ):
        if lines[idx].strip():
            diff.append(neutralize_line(lines[idx]))
        idx += 1
    return tuple(diff[:MAX_DIFF_LINES]), idx


def _parse_mutate(head: str, root: Path) -> list[FailureItem]:
    items: list[FailureItem] = []
    lines = head.splitlines()
    idx = 0
    while idx < len(lines) and len(items) < MAX_ITEMS_PER_CHECK:
        line = lines[idx]
        if match := _MUTATE_SURVIVED.match(line):
            rel = normalize_path(match.group(2), root)
            diff, idx = _collect_mutate_diff(lines, idx + 1)
            msg = f"surviving mutant {match.group(1)}"
            items.append(FailureItem("mutate", match.group(1), rel, int(match.group(3)), msg, diff))
            continue
        if line.startswith(("UNRUN ", "ERROR ")):
            items.append(FailureItem("mutate", "mutate", None, None, _clip(line)))
        idx += 1
    return items


def _parse_generic(check_id: str, tail: str, root: Path) -> list[FailureItem]:
    if found := _parse_line_oriented(check_id, tail, root):
        return found
    raw_lines = [neutralize_line(ln) for ln in tail.splitlines() if ln.strip()]
    if not raw_lines:
        return [FailureItem(check_id, check_id, None, None, "check failed with empty log")]
    return [
        FailureItem(
            check_id, check_id, None, None, _clip(raw_lines[-1]), tuple(raw_lines[-MAX_DIFF_LINES:])
        )
    ]


_PARSERS = {
    "ruff": _parse_ruff,
    "format": _parse_format,
    "typecheck": _parse_typecheck,
    "mutate": _parse_mutate,
}


def parse_log(check_id: str, log_path: Path, returncode: int, root: Path) -> list[FailureItem]:
    """Extract structured failure items from one failed check's log."""
    if not log_path.is_file():
        return [FailureItem(check_id, check_id, None, None, f"missing log {log_path}")]
    head, tail = _read_log_edges(log_path)
    if infra := _infra_failure(check_id, returncode, tail):
        return infra
    if check_id.startswith("pytest-"):
        parsed = _parse_pytest(check_id, head, tail, root)
    elif parser := _PARSERS.get(check_id):
        parsed = parser(head, root)
    elif check_id in ("vulture", "shellcheck", "quality"):
        parsed = _parse_line_oriented(check_id, head, root)
    else:
        parsed = []
    return parsed or _parse_generic(check_id, tail, root)


def extract_failures(result: dict, root: Path) -> list[FailureItem]:
    """Extract failure items for every failed check row in `result`."""
    items: list[FailureItem] = []
    for row in result.get("results", ()):
        if row["returncode"] != 0:
            items.extend(parse_log(row["id"], Path(row["log"]), row["returncode"], root))
    return items
