"""Migrated cross-tool review regressions."""

from __future__ import annotations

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


def test_prompt_demands_the_smallest_remedy_without_weakening_safety():
    """A reviewer can create more machinery or mislabel a real safety boundary as excess."""
    prompt = build_review_prompt(ReviewTarget(prompt="Review."))
    assert "Challenge accidental complexity in the target and in your own remedies" in prompt
    assert "Prefer the smallest behavior-preserving remedy" in prompt
    assert "Report only findings that are valid, reachable and proportionate" in prompt
    assert "do not propose new machinery without demonstrated need" in prompt
    assert "Security, data-loss, irreversible-operation, explicit-authority and recovery" in prompt
    assert "mandatory, not overengineering" in prompt


def test_prompt_lets_the_reviewer_run_the_work_but_not_change_it():
    """Escaping bug: a reviewer told it is read-only judged tests it never ran."""
    prompt = build_review_prompt(ReviewTarget(prompt="Review."))
    assert "colleague's pull request" in prompt
    assert "Run any command or test" in prompt
    assert "Never change code or files" in prompt
    assert "read-only" not in prompt


def test_prompt_asks_for_proof_and_grades_only_product_behavior():
    """Baseline noise: unproven findings and setup faults graded as product failures."""
    prompt = build_review_prompt(ReviewTarget("Review.", check_root="/run", scenarios=("a",)))
    assert "A finding whose quote is not in its file is withheld from the worker." in prompt
    assert "Do not report wording, naming, style, formatting or preference" in prompt
    assert "A scenario fails only when the product behaves wrongly." in prompt
    assert "report could_not_run and name that fault in the reason" in prompt


def test_prompt_asks_for_all_mandatory_security_lens_checks():
    """Escaping bug: one Security Lens copy can silently retain the old four checks."""
    prompt = build_review_prompt(ReviewTarget(prompt="Review."))
    sentence = next(
        line for line in prompt.splitlines() if line.startswith("Run the Security Lens")
    )
    for check in CHECKS:
        assert check in sentence
    assert "security_lens" in sentence
    assert "null" in sentence
    assert "1-based index" in sentence


def test_prompt_requires_real_implementation_proof_own_input_and_scoped_fix_rounds():
    """Bug: reviewers read diffs or rerun only the guide, miss UI bugs or expand fix rounds."""
    review = build_review_prompt(ReviewTarget(prompt="Review."))
    check = build_review_prompt(ReviewTarget("Review.", check_root="/run", scenarios=("a", "b")))
    for prompt in (review, check):
        assert "real implementation" in prompt
        assert "declared end-to-end environment" in prompt
        assert "at least one input or flow of your own" in prompt
        assert "visible UI" in prompt
        assert "390x844" in prompt and "1440x900" in prompt
        assert "desktop skill" in prompt
        assert "as an absolute path under a directory you were given" in prompt
        assert "minor style points and unlikely edge cases never start a fix round" in prompt
        assert "reviewing a fix, check only that fix" in prompt
    assert "never writing into the review root" in review
    assert check.count("390x844") == 1
    assert "/run/evidence" in check
    assert "Scenario IDs: a, b." in check


def test_round_two_prompt_narrows_scope_and_round_one_matches_baseline():
    """Round 2+ limits scope to the fix with one MUST-FIX rule; round 1 stays byte-for-byte."""
    round_one_plain = build_review_prompt(ReviewTarget(prompt="Review."))
    round_one_check = build_review_prompt(
        ReviewTarget("Review.", check_root="/run", scenarios=("a",))
    )
    for prompt in (round_one_plain, round_one_check):
        assert (
            "MUST-FIX is a security defect, data loss or unmet acceptance criterion; "
            "SHOULD-FIX is any other real defect or gap."
        ) in prompt
        assert "This is review round" not in prompt
        assert "real harm in normal use" not in prompt
    assert build_review_prompt(ReviewTarget(prompt="Review.", round_number=1)) == round_one_plain

    round_two_plain = build_review_prompt(ReviewTarget(prompt="Review.", round_number=2))
    round_two_check = build_review_prompt(
        ReviewTarget("Review.", check_root="/run", scenarios=("a",), round_number=2)
    )
    for prompt in (round_two_plain, round_two_check):
        assert "This is review round 2." in prompt
        assert "Limit your review to the fix from the previous round" in prompt
        assert "MUST-FIX is only real harm in normal use or a real security hole; " in prompt
        assert "SHOULD-FIX is any other real defect in that fix." in prompt
        assert "unmet acceptance criterion" not in prompt
