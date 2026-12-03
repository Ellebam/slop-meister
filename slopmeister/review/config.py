"""Reviewer defaults and timeout configuration."""

from __future__ import annotations

from dataclasses import dataclass, field
import os
from pathlib import Path
import tomllib

from slopmeister.review.schema import CrossToolReviewError, ReviewDirection, ReviewErrorCategory

DEFAULT_CONFIG_PATH = Path(__file__).with_name("defaults.toml")
DEFAULT_COMMAND_TIMEOUT_SECONDS = 1800
TOOLS = ("codex", "claude")
TIERS = ("strong", "cheap")
STRONG_EFFORTS = ("high", "xhigh", "max")


@dataclass(frozen=True)
class ReviewerConfig:
    codex_model: str
    codex_effort: str
    claude_model: str
    claude_effort: str
    cheap: dict[str, tuple[str, str]] = field(default_factory=dict)
    kinds: dict[str, str] = field(default_factory=dict)
    strong: frozenset[str] = frozenset()

    def tier(self, tool: str, tier: str) -> tuple[str, str]:
        """The model and effort of one tool on one tier."""
        if tier == "cheap":
            return self.cheap[tool]
        return getattr(self, f"{tool}_model"), getattr(self, f"{tool}_effort")

    def tier_of(self, model: str) -> str:
        if any(model == cheap for cheap, _ in self.cheap.values()):
            return "cheap"
        strong = model in (self.codex_model, self.claude_model) or model in self.strong
        return "strong" if strong else "other"

    def for_direction(self, direction: ReviewDirection) -> tuple[str, str]:
        if direction == ReviewDirection.CODEX_TO_CLAUDE:
            return self.claude_model, self.claude_effort
        return self.codex_model, self.codex_effort


def _refusal(message: str) -> CrossToolReviewError:
    return CrossToolReviewError(message, category=ReviewErrorCategory.START_PRECONDITION)


def _pair(payload: dict, name: str, source: Path) -> tuple[str, str]:
    table: object = payload
    for part in name.split("."):
        table = table.get(part) if isinstance(table, dict) else None
    values = [table.get(key) if isinstance(table, dict) else None for key in ("model", "effort")]
    for key, value in zip(("model", "effort"), values, strict=True):
        if not isinstance(value, str) or not value.strip():
            raise _refusal(f"reviewer config {source} lacks [{name}].{key}")
    return values[0], values[1]


def _tiers(payload: dict, source: Path) -> tuple[dict, dict[str, str], frozenset[str]]:
    """The cheap tier per tool, the default tier per task kind and the further strong models.
    A file without them has only the strong tier."""
    cheap = {tool: _pair(payload, f"cheap.{tool}", source) for tool in TOOLS if "cheap" in payload}
    kinds = payload.get("kinds", {})
    strong = payload.get("strong", [])
    if not isinstance(kinds, dict) or any(tier not in TIERS for tier in kinds.values()):
        raise _refusal(f"reviewer config {source} lacks a strong or cheap tier per [kinds] entry")
    if not isinstance(strong, list) or not all(isinstance(model, str) for model in strong):
        raise _refusal(f"reviewer config {source} lacks a strong list of model names")
    return cheap, dict(kinds), frozenset(strong)


def load_config(path: Path | None = None) -> ReviewerConfig:
    source = path or DEFAULT_CONFIG_PATH
    try:
        payload = tomllib.loads(source.read_text(encoding="utf-8"))
    except OSError as error:
        raise _refusal(f"reviewer config could not be read: {source}: {error}") from error
    except tomllib.TOMLDecodeError as error:
        raise _refusal(f"reviewer config is not valid TOML: {source}: {error}") from error
    codex, claude = (_pair(payload, tool, source) for tool in TOOLS)
    return ReviewerConfig(*codex, *claude, *_tiers(payload, source))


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
