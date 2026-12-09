"""Review result types, JSON schema and verdict validation."""

from __future__ import annotations

from collections.abc import Mapping
from dataclasses import dataclass
from enum import StrEnum
import json
from pathlib import PurePosixPath

VALID_SEVERITIES = {"MUST-FIX", "SHOULD-FIX"}
FINDING_KEYS = {"severity", "file", "line", "title", "failure", "evidence", "suggested_action"}
SCENARIO_STATUSES = {"pass", "fail", "could_not_run"}
CHECK_KEYS = {"scenarios", "guide_findings"}


class ReviewErrorCategory(StrEnum):
    START_PRECONDITION = "START_PRECONDITION"
    TIMEOUT = "TIMEOUT"
    INVALID_REVIEWER_JSON = "INVALID_REVIEWER_JSON"
    CONTROL_FAILURE = "CONTROL_FAILURE"
    EXECUTION_FAILURE = "EXECUTION_FAILURE"


class CrossToolReviewError(RuntimeError):
    """Report a review boundary failure with process and mutation evidence."""

    def __init__(
        self,
        message: str,
        **details,
    ) -> None:
        super().__init__(message)
        self.category = ReviewErrorCategory(
            details.get("category", ReviewErrorCategory.CONTROL_FAILURE)
        )
        self.mutation_state = details.get("mutation_state")
        self.raw_stdout = details.get("raw_stdout")
        self.stderr_tail = details.get("stderr_tail")
        self.process_stopped = details.get("process_stopped", False)


class ReviewDirection(StrEnum):
    """A worker tool and the tool that reviews its work, written `<worker>-to-<reviewer>`."""

    CLAUDE_TO_CODEX = "claude-to-codex"
    CODEX_TO_CLAUDE = "codex-to-claude"
    AGY_TO_CODEX = "agy-to-codex"
    AGY_TO_CLAUDE = "agy-to-claude"
    CLAUDE_TO_AGY = "claude-to-agy"
    CODEX_TO_AGY = "codex-to-agy"
    CLAUDE_TO_CLAUDE = "claude-to-claude"
    CODEX_TO_CODEX = "codex-to-codex"
    AGY_TO_AGY = "agy-to-agy"

    @property
    def worker(self) -> str:
        return self.value.split("-to-")[0]

    @property
    def reviewer(self) -> str:
        return self.value.split("-to-")[1]


@dataclass(frozen=True)
class ReviewFinding:
    severity: str
    file: str
    line: int
    title: str
    failure: str
    evidence: tuple[tuple[str, str], ...]
    suggested_action: str


@dataclass(frozen=True)
class SecurityLens:
    finding: int | None
    checks: tuple[str, ...]
    evidence: str


@dataclass(frozen=True)
class Scenario:
    id: str
    status: str
    reason: str
    evidence: tuple[tuple[str, str], ...]


@dataclass(frozen=True)
class ReviewResult:
    findings: tuple[ReviewFinding, ...]
    security_lens: SecurityLens
    preexisting_dirty: bool = False
    scenarios: tuple[Scenario, ...] = ()
    guide_findings: tuple[tuple[str, str], ...] = ()
    withheld: tuple[str, ...] = ()
    usage: dict[str, int] | None = None


def _invalid(message: str) -> CrossToolReviewError:
    return CrossToolReviewError(message, category=ReviewErrorCategory.INVALID_REVIEWER_JSON)


def _string(item: Mapping[str, object], key: str, label: str = "finding") -> str:
    value = item.get(key)
    if not isinstance(value, str) or not value.strip():
        raise _invalid(f"{label}.{key} must be a non-empty string")
    return value


def _file(value: object) -> str:
    if not isinstance(value, str):
        raise _invalid("finding.file must be a string")
    if not value:
        raise _invalid("finding.file must not be empty")
    if any(ord(char) < 32 or ord(char) == 127 for char in value):
        raise _invalid("finding.file contains control characters")
    if "\n" in value or "\r" in value or "|" in value:
        raise _invalid("finding.file contains gate-breaking characters")
    path = PurePosixPath(value)
    if path.is_absolute():
        raise _invalid("finding.file must be repo-relative")
    if any(part in {"", ".", ".."} for part in path.parts):
        raise _invalid("finding.file must not contain dot segments")
    return value


def _finding(item: object) -> ReviewFinding:
    if not isinstance(item, dict):
        raise _invalid("each finding must be an object")
    if not set(item) <= FINDING_KEYS:
        raise _invalid("review finding contains unknown keys")
    severity = _string(item, "severity")
    if severity not in VALID_SEVERITIES:
        raise _invalid(f"invalid finding.severity: {severity}")
    line = item.get("line")
    if isinstance(line, bool) or not isinstance(line, int) or line < 1:
        raise _invalid("finding.line must be a positive integer")
    return ReviewFinding(
        severity,
        _file(item.get("file")),
        line,
        _string(item, "title"),
        _string(item, "failure"),
        _evidence(item.get("evidence")),
        _string(item, "suggested_action"),
    )


def _evidence(value: object) -> tuple[tuple[str, str], ...]:
    """The quotes the runner checks before a finding reaches the worker."""
    if not isinstance(value, list) or not value:
        raise _invalid("finding.evidence must be a non-empty list")
    cited = []
    for item in value:
        if not isinstance(item, dict) or set(item) != {"path", "quote"}:
            raise _invalid("invalid finding.evidence shape")
        path = _string(item, "path", "evidence")
        if not path.isprintable():
            raise _invalid("evidence.path contains control characters")
        cited.append((path, _string(item, "quote", "evidence")))
    return tuple(cited)


def _security_lens(value: object, count: int) -> SecurityLens:
    if not isinstance(value, dict):
        raise _invalid("review JSON must contain security_lens")
    if not set(value) <= {"finding", "checks", "evidence"}:
        raise _invalid("security_lens contains unknown keys")
    if "finding" not in value:
        raise _invalid("security_lens.finding must be an integer or null")
    index, checks = value["finding"], value.get("checks")
    if index is not None and (
        isinstance(index, bool) or not isinstance(index, int) or not 1 <= index <= count
    ):
        raise _invalid("security_lens.finding must index an existing finding")
    if (
        not isinstance(checks, list)
        or not checks
        or not all(isinstance(c, str) and c.strip() for c in checks)
    ):
        raise _invalid("security_lens.checks must be a non-empty list of non-empty strings")
    return SecurityLens(index, tuple(checks), _string(value, "evidence", "security_lens"))


def parse_review_json(raw: str, check: bool = False) -> ReviewResult:
    try:
        payload = json.loads(raw)
    except json.JSONDecodeError as error:
        raise _invalid(f"review JSON is malformed: {error.msg}") from error
    if not isinstance(payload, dict):
        raise _invalid("review JSON root must be an object")
    if not set(payload) <= {"findings", "security_lens"} | (CHECK_KEYS if check else set()):
        raise _invalid("review JSON root contains unknown keys")
    rows = payload.get("findings")
    if not isinstance(rows, list):
        raise _invalid("review JSON must contain findings list")
    findings = tuple(_finding(row) for row in rows)
    return ReviewResult(findings, _security_lens(payload.get("security_lens"), len(findings)))


def review_json_schema(check: bool = False) -> str:
    properties = {
        "security_lens": _lens_schema(),
        "findings": {"type": "array", "items": _finding_schema()},
    }
    if check:
        properties.update(_check_schema())
    return json.dumps(
        {
            "type": "object",
            "additionalProperties": False,
            "required": sorted(properties),
            "properties": properties,
        },
        sort_keys=True,
    )


def _strings(*names: str) -> dict:
    return {
        "type": "object",
        "additionalProperties": False,
        "required": list(names),
        "properties": {name: {"type": "string"} for name in names},
    }


def _check_schema() -> dict:
    scenario = _strings("id", "status", "reason")
    scenario["required"].append("evidence")
    scenario["properties"]["status"] = {"type": "string", "enum": sorted(SCENARIO_STATUSES)}
    scenario["properties"]["evidence"] = {"type": "array", "items": _strings("path", "quote")}
    return {
        "scenarios": {"type": "array", "items": scenario},
        "guide_findings": {"type": "array", "items": _strings("scenario", "problem")},
    }


def _finding_schema() -> dict:
    return {
        "type": "object",
        "additionalProperties": False,
        "required": sorted(FINDING_KEYS),
        "properties": {
            "severity": {"type": "string", "enum": sorted(VALID_SEVERITIES)},
            "file": {"type": "string"},
            "line": {"type": "integer", "minimum": 1},
            "title": {"type": "string"},
            "failure": {"type": "string"},
            "evidence": {"type": "array", "minItems": 1, "items": _strings("path", "quote")},
            "suggested_action": {"type": "string"},
        },
    }


def _lens_schema() -> dict:
    return {
        "type": "object",
        "additionalProperties": False,
        "required": ["finding", "checks", "evidence"],
        "properties": {
            "finding": {"type": ["integer", "null"], "minimum": 1},
            "checks": {"type": "array", "minItems": 1, "items": {"type": "string"}},
            "evidence": {"type": "string"},
        },
    }
