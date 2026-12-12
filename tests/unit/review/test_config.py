"""Migrated cross-tool review regressions."""

from __future__ import annotations

from pathlib import Path

import pytest

from slopmeister.review.command import (
    build_review_command,
)
import slopmeister.review.config as config_module
from slopmeister.review.config import COUNCIL, ReviewerConfig, load_config
from slopmeister.review.prompt import ReviewTarget
from slopmeister.review.schema import (
    CrossToolReviewError,
    ReviewDirection,
)
from tests.support.review_helpers import (
    DEFAULTS,
    REPO_DIR,
    canned_cli,
)

TABLES = [f"{term}.{tool}" for term in ("default", "advanced", "light") for tool in COUNCIL]
TABLES.remove("light.agy")


def terms_toml(*, skip: str = "", **models: str) -> str:
    """Every term table with model m, a named table with its own model, one table left out."""
    return "".join(
        f'[{name}]\nmodel = "{models.get(name.replace(".", "_"), "m")}"\neffort = "high"\n'
        for name in TABLES
        if name != skip
    )


def test_config_file_values_reach_reviewer_argv(tmp_path: Path):
    """Escaping bug: a model bump in the data file is silently ignored and the old model reviews."""
    config_path = tmp_path / "defaults.toml"
    config_path.write_text(
        terms_toml(default_codex="codex-bumped", default_claude="claude-bumped"), encoding="utf-8"
    )
    config = load_config(config_path)
    target = ReviewTarget(prompt="Review.")
    codex_argv = build_review_command(ReviewDirection.CLAUDE_TO_CODEX, target, config=config)
    claude_argv = build_review_command(ReviewDirection.CODEX_TO_CLAUDE, target, config=config)
    Path(codex_argv[codex_argv.index("--output-schema") + 1]).unlink(missing_ok=True)

    assert codex_argv[codex_argv.index("--model") + 1] == "codex-bumped"
    assert "model_reasoning_effort='high'" in codex_argv
    assert claude_argv[claude_argv.index("--model") + 1] == "claude-bumped"
    assert claude_argv[claude_argv.index("--effort") + 1] == "high"


def test_committed_config_carries_every_term_of_every_tool():
    """Escaping bug: the committed defaults file loses a term and a review, launch or council
    starts on the wrong model or not at all."""
    config = load_config()
    expected = {
        term: {tool: tuple(DEFAULTS[term][tool].values()) for tool in DEFAULTS[term]}
        for term in ("default", "advanced", "light")
    }
    reviewers = {"codex": ("gpt-6.3-astra", "high")}
    assert config == ReviewerConfig(expected, DEFAULTS["kinds"], DEFAULTS["cheapest"], reviewers)
    assert set(config.terms["default"]) == set(config.terms["advanced"]) == set(COUNCIL)
    assert set(config.terms["light"]) == {"claude", "codex"}


def test_committed_config_sorts_models_into_terms():
    """Bug: an advanced or light model counts as the default for a review, or the weekly count
    misfiles a model."""
    config = load_config()
    assert config.tier("claude", "light") == ("claude-sonnet-5-5", "high")
    assert config.tier("codex", "default") == (DEFAULTS["default"]["codex"]["model"], "high")
    names = (
        "claude-sonnet-5-5", "gpt-6.1-terra", "claude-opus-5-5", "claude-fable-5-2",
        "claude-haiku-5-5", "gpt-6-luna", "x",
    )  # fmt: skip
    assert [config.tier_of(name) for name in names] == [
        "light", "light", "default", "advanced", "cheapest", "cheapest", "other",
    ]  # fmt: skip


def test_reviewer_entry_moves_codex_reviews_and_no_launch():
    """Bug: Codex reviews stay on the launch default, or the reviewer model leaks into launches or
    into a tool without an entry."""
    config = load_config()
    assert config.for_direction(ReviewDirection.CLAUDE_TO_CODEX) == ("gpt-6.3-astra", "high")
    assert config.for_direction(ReviewDirection.CODEX_TO_CODEX) == ("gpt-6.3-astra", "high")
    assert config.tier("codex", "default") == ("gpt-6.2-sol", "high")
    assert config.for_direction(ReviewDirection.CODEX_TO_CLAUDE) == config.tier("claude", "default")


def test_cheapest_tier_reaches_every_tool():
    """Bug: a bumped or swapped entry or a lost rule line leaves workers a wrong model name, or
    lets a sweep send client data to another provider's model. agy reads the Codex rendering."""
    cheapest = DEFAULTS["cheapest"]
    assert set(cheapest) == {"claude", "codex", "agy"}
    for tool in ("claude", "codex"):
        rule = (REPO_DIR / "dist" / tool / "skills/plot-session/swarm-mode.md").read_text(
            encoding="utf-8"
        )
        assert f"Haiku in Claude Code (`{cheapest['claude']}`" in rule
        assert f"Luna in Codex (`{cheapest['codex']}`" in rule
        assert f"Flash-Lite in agy (`{cheapest['agy']}`" in rule
        assert "`TypeName` `research` with `Model` `flash_lite` in `invoke_subagent`" in rule
        assert "or on another provider's model, it gets no client data." in rule


@pytest.mark.parametrize(
    "toml_text, match",
    [
        ("", r"lacks \[default\.claude\]\.model"),
        (terms_toml(skip="advanced.agy"), r"lacks \[advanced\.agy\]\.model"),
        (terms_toml(skip="light.codex"), r"lacks \[light\.codex\]\.model"),
        (terms_toml(default_codex=""), r"lacks \[default\.codex\]\.model"),
        ('[default.claude]\nmodel = 3\neffort = "high"\n', r"lacks \[default\.claude\]\.model"),
        (terms_toml() + '[reviewer.codex]\nmodel = "m"\n', r"lacks \[reviewer\.codex\]\.effort"),
        ("not toml [", "not valid TOML"),
        (terms_toml() + '[kinds]\nroutine = "cheapest"\n', "default or light tier"),
        (terms_toml() + '[kinds]\nplanning = "advanced"\n', "default or light tier"),
    ],
)
def test_load_config_fails_closed_naming_the_missing_key(
    tmp_path: Path, toml_text: str, match: str
):
    path = tmp_path / "c.toml"
    path.write_text(toml_text, encoding="utf-8")
    with pytest.raises(CrossToolReviewError, match=match) as raised:
        load_config(path)
    assert raised.value.category.value == "START_PRECONDITION"


def test_load_config_missing_file_fails_closed(tmp_path: Path):
    with pytest.raises(CrossToolReviewError, match="could not be read") as raised:
        load_config(tmp_path / "absent.toml")
    assert raised.value.category.value == "START_PRECONDITION"


def test_default_config_path_is_anchored_beside_the_cli(tmp_path: Path, monkeypatch, capsys):
    """Escaping bug: an absolute invocation from another checkout cannot find its defaults."""
    assert (
        config_module.DEFAULT_CONFIG_PATH == REPO_DIR / "slopmeister" / "review" / "defaults.toml"
    )
    monkeypatch.chdir(tmp_path)
    monkeypatch.delenv("CROSS_TOOL_REVIEW_TIMEOUT_SECONDS", raising=False)
    module = canned_cli(monkeypatch, tmp_path)
    assert (
        module.main(
            [
                "review",
                "--direction",
                "codex-to-claude",
                "--mode",
                "plan",
                "--prompt",
                "Review.",
            ]
        )
        == 0
    )
    err = capsys.readouterr().err
    claude = DEFAULTS["default"]["claude"]
    assert f"model={claude['model']} effort={claude['effort']}" in err
