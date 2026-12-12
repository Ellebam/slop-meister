"""Reviewer defaults and timeout configuration."""

from __future__ import annotations

from dataclasses import dataclass, field
import os
from pathlib import Path
import tomllib

from slopmeister.review.schema import CrossToolReviewError, ReviewDirection, ReviewErrorCategory

DEFAULT_CONFIG_PATH = Path(__file__).with_name("defaults.toml")
DEFAULT_COMMAND_TIMEOUT_SECONDS = 1800
TOOLS = ("claude", "codex")
COUNCIL = ("claude", "codex", "agy")
TERMS = ("default", "advanced", "light")
TIERS = ("default", "light")
STRONG_EFFORTS = ("high", "xhigh", "max")


@dataclass(frozen=True)
class ReviewerConfig:
    """The model and effort of each term per tool, the launch tier of each task kind, the
    cheapest model per tool, which the weekly count names but no launch uses, and the model and
    effort of each tool that reviews on another model than its default."""

    terms: dict[str, dict[str, tuple[str, str]]]
    kinds: dict[str, str] = field(default_factory=dict)
    cheapest: dict[str, str] = field(default_factory=dict)
    reviewers: dict[str, tuple[str, str]] = field(default_factory=dict)

    def tier(self, tool: str, term: str) -> tuple[str, str]:
        """The model and effort of one tool for one term."""
        return self.terms[term][tool]

    def tier_of(self, model: str) -> str:
        for term in TERMS:
            if any(model == entry for entry, _ in self.terms[term].values()):
                return term
        return "cheapest" if model in self.cheapest.values() else "other"

    def for_direction(self, direction: ReviewDirection) -> tuple[str, str]:
        tool = direction.reviewer
        return self.reviewers.get(tool) or self.tier(tool, "default")


def _refusal(message: str) -> CrossToolReviewError:
    return CrossToolReviewError(message, category=ReviewErrorCategory.START_PRECONDITION)


def _pair(payload: dict, name: str, source: Path) -> tuple[str, str]:
    table: object = payload
    for part in name.split("."):
        table = table.get(part) if isinstance(table, dict) else None
    values: list[str] = []
    for key in ("model", "effort"):
        value = table.get(key) if isinstance(table, dict) else None
        if not isinstance(value, str) or not value.strip():
            raise _refusal(f"reviewer config {source} lacks [{name}].{key}")
        values.append(value)
    return values[0], values[1]


def _terms(payload: dict, source: Path) -> dict[str, dict[str, tuple[str, str]]]:
    """Every tool has a default and an advanced model. agy has no light model."""
    return {
        term: {
            tool: _pair(payload, f"{term}.{tool}", source)
            for tool in COUNCIL
            if term != "light" or tool != "agy"
        }
        for term in TERMS
    }


def load_config(path: Path | None = None) -> ReviewerConfig:
    source = path or DEFAULT_CONFIG_PATH
    try:
        payload = tomllib.loads(source.read_text(encoding="utf-8"))
    except OSError as error:
        raise _refusal(f"reviewer config could not be read: {source}: {error}") from error
    except tomllib.TOMLDecodeError as error:
        raise _refusal(f"reviewer config is not valid TOML: {source}: {error}") from error
    kinds = payload.get("kinds", {})
    if not isinstance(kinds, dict) or any(tier not in TIERS for tier in kinds.values()):
        raise _refusal(f"reviewer config {source} lacks a default or light tier per [kinds] entry")
    reviewers = {
        tool: _pair(payload, f"reviewer.{tool}", source)
        for tool in COUNCIL
        if tool in payload.get("reviewer", {})
    }
    cheapest = dict(payload.get("cheapest", {}))
    return ReviewerConfig(_terms(payload, source), dict(kinds), cheapest, reviewers)


def command_timeout_seconds() -> int:
    raw = os.environ.get("CROSS_TOOL_REVIEW_TIMEOUT_SECONDS")
    if raw is None:
        return DEFAULT_COMMAND_TIMEOUT_SECONDS
    try:
        timeout = int(raw)
    except ValueError as error:
        raise CrossToolReviewError(
            "CROSS_TOOL_REVIEW_TIMEOUT_SECONDS must be an integer",
            category=ReviewErrorCategory.START_PRECONDITION,
        ) from error
    if timeout < 1:
        raise CrossToolReviewError(
            "CROSS_TOOL_REVIEW_TIMEOUT_SECONDS must be >= 1",
            category=ReviewErrorCategory.START_PRECONDITION,
        )
    return timeout
