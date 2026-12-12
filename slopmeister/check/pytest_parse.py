"""Extract structured failure records from pytest logs (both --tb=short and --tb=auto)."""

from collections.abc import Callable, Sequence
from dataclasses import dataclass
from pathlib import Path
import re

_PYTEST_SUMMARY = re.compile(r"^(FAILED|ERROR) ([^\s:]+\.py::.+?)(?: - (.*))?$")
_PYTEST_SECTION = re.compile(r"^=+ (FAILURES|ERRORS|short test summary info|slowest .+) =+$")
_PYTEST_BLOCK = re.compile(r"^_+ (.+?) _+$")
_PYTEST_FRAME = re.compile(r"^([^\s:]+\.py):(\d+):\s*(?:in (.+)|([A-Za-z_][\w.]*.*))$")
_PYTEST_COLLECT = re.compile(r"^ERROR collecting ([^\s]+\.py)")


@dataclass(frozen=True)
class RawPytestFailure:
    target: str
    file: str | None
    line: int | None
    message: str
    diff: tuple[str, ...]


def _summary_nodes(tail: str) -> list[tuple[str, str, str]]:
    found: list[tuple[str, str, str]] = []
    for line in tail.splitlines():
        if match := _PYTEST_SUMMARY.match(line.strip()):
            found.append((match.group(1), match.group(2).strip(), (match.group(3) or "").strip()))
    return found


def _pytest_blocks(head: str) -> list[tuple[str, list[str]]]:
    blocks: list[tuple[str, list[str]]] = []
    in_section, title, body = False, None, []
    for line in head.splitlines():
        if sec := _PYTEST_SECTION.match(line):
            if title is not None:
                blocks.append((title, body))
                title, body = None, []
            in_section = sec.group(1) in ("FAILURES", "ERRORS")
            continue
        if not in_section:
            continue
        if blk := _PYTEST_BLOCK.match(line):
            if title is not None:
                blocks.append((title, body))
            title, body = blk.group(1).strip(), []
        elif title is not None:
            body.append(line)
    if title is not None:
        blocks.append((title, body))
    return blocks


def _match_nodeid(title: str, nodes: Sequence[tuple[str, str, str]], file: str | None) -> str:
    clean = re.sub(r"^ERROR at (?:setup|teardown) of ", "", title).strip()
    for _, nodeid, _ in nodes:
        if nodeid.endswith("::" + clean) or clean in nodeid:
            return nodeid
    return f"{file}::{clean}" if file else clean


def _scan_body(
    body: Sequence[str], normalize: Callable[[str | None], str | None]
) -> tuple[str | None, int | None, str, list[str]]:
    file_path: str | None = None
    line_no: int | None = None
    code_line = ""
    e_lines: list[str] = []
    for idx, raw in enumerate(body):
        if raw.startswith("E   "):
            e_lines.append(raw[4:].rstrip())
            continue
        if raw.startswith("> "):
            code_line = raw[2:].strip()
            continue
        frame = _PYTEST_FRAME.match(raw.strip())
        norm = normalize(frame.group(1)) if frame else None
        if frame and norm:
            file_path, line_no = norm, int(frame.group(2))
            next_line = body[idx + 1] if idx + 1 < len(body) else ""
            code_line = next_line.strip() if next_line.startswith("    ") else code_line
    return file_path, line_no, code_line, e_lines


def _collection_errors(
    text: str, normalize: Callable[[str | None], str | None], max_items: int
) -> list[RawPytestFailure]:
    items: list[RawPytestFailure] = []
    lines = text.splitlines()
    for idx, line in enumerate(lines):
        if match := _PYTEST_COLLECT.match(line.strip()):
            rel = normalize(match.group(1))
            snippet = tuple(ln.strip() for ln in lines[idx + 1 : idx + 7] if ln.strip())
            msg = snippet[-1] if snippet else line.strip()
            items.append(RawPytestFailure(rel or "pytest", rel, None, msg, snippet))
    return items[:max_items]


def parse_pytest_log(
    head: str,
    tail: str,
    root: Path,
    *,
    normalize: Callable[[str | None, Path], str | None],
    max_diff: int,
) -> list[RawPytestFailure]:
    """Parse FAILURES/ERRORS blocks, falling back to summary nodes and collection errors."""

    def norm(raw: str | None) -> str | None:
        return normalize(raw, root)

    nodes = _summary_nodes(tail)
    blocks = _pytest_blocks(head)
    if blocks:
        out: list[RawPytestFailure] = []
        for title, body in blocks:
            file_path, line_no, code_line, e_lines = _scan_body(body, norm)
            nodeid = _match_nodeid(title, nodes, file_path)
            if file_path is None and "::" in nodeid:
                file_path = norm(nodeid.split("::", 1)[0])
            message = e_lines[0] if e_lines else title
            diff = ([code_line] if code_line else []) + [
                "E " + item for item in e_lines if item.strip()
            ]
            out.append(
                RawPytestFailure(nodeid, file_path, line_no, message, tuple(diff[:max_diff]))
            )
        return out
    if nodes:
        return [
            RawPytestFailure(nodeid, norm(nodeid.split("::", 1)[0]), None, msg or kind, ())
            for kind, nodeid, msg in nodes
        ]
    return _collection_errors(tail, norm, max_items=max_diff)
