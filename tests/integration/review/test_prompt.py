"""Migrated cross-tool review regressions."""

from __future__ import annotations

from pathlib import Path

from slopmeister.review.prompt import ReviewTarget, build_review_prompt

CHECKS = (
    "secrets and sensitive-data handling",
    "untrusted inputs and trust-boundary validation",
    "authentication, authorization and privilege boundaries",
    "injection, unsafe evaluation and command execution",
    "output encoding, logging and data exposure",
    "filesystem and path safety including traversal and temporary-file permissions",
    "process isolation and lifecycle safety",
    "resource exhaustion, blocking and denial-of-service risks",
    "dependency and supply-chain integrity",
    "safe execution of target code during review or testing",
)


def test_prompt_asks_for_all_mandatory_security_lens_checks():
    """Escaping bug: one Security Lens copy can silently retain the old four checks."""
    prompt = build_review_prompt(ReviewTarget(prompt="Review."))
    sentence = next(
        line for line in prompt.splitlines() if line.startswith("Run the Security Lens")
    )
    agreement = (Path(__file__).resolve().parents[3] / "plots/code/plot.md").read_text()
    for check in CHECKS:
        assert check in sentence
        assert check in agreement
    assert "security_lens" in sentence
    assert "null" in sentence
    assert "1-based index" in sentence
