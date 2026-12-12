"""Reviewer failure classification without any process."""

import os
from pathlib import Path

from hypothesis import example, given
from hypothesis import strategies as st
import pytest

from slopmeister.review.process import CommandResult
from slopmeister.review.prompt import ReviewTarget
from slopmeister.review.result import _inside, check_returncode, withhold_unverified
from slopmeister.review.schema import (
    CrossToolReviewError,
    ReviewFinding,
    ReviewResult,
    SecurityLens,
    _file,
)


def test_failure_detail_names_a_cause_reported_only_on_stdout():
    """Escaping bug: the gate showed Codex's stdin banner and hid a model capacity failure."""
    review = CommandResult(
        1,
        stdout='{"type":"error","message":"Selected model is at capacity"}',
        stderr="Reading additional input from stdin...",
    )
    with pytest.raises(CrossToolReviewError) as raised:
        check_returncode(review)
    assert raised.value.stderr_tail is not None
    assert "Selected model is at capacity" in raised.value.stderr_tail[-1]


def test_failure_detail_masks_secrets_from_both_channels():
    """Escaping bug: adding stdout to the failure detail leaked credentials into the gate."""
    review = CommandResult(
        1,
        stdout="OPENAI_API_KEY=private-stdout-value",
        stderr="GITHUB_TOKEN=private-stderr-value",
    )
    with pytest.raises(CrossToolReviewError) as raised:
        check_returncode(review)
    assert raised.value.stderr_tail is not None
    shown = str(raised.value) + "\n".join(raised.value.stderr_tail)
    assert "OPENAI_API_KEY" in shown and "GITHUB_TOKEN" in shown
    assert "private-stdout-value" not in shown and "private-stderr-value" not in shown


def _finding(file: str, path: str, quote: str = "guard()") -> ReviewFinding:
    return ReviewFinding("MUST-FIX", file, 1, "t", "f", ((path, quote),), "a")


@pytest.fixture
def review(tmp_path):
    """A review root, a read directory and a check run root, each holding one quotable file."""
    root, outside, run = tmp_path / "repo", tmp_path / "notes", tmp_path / "run"
    for directory in (root, outside, run / "evidence"):
        directory.mkdir(parents=True)
    (root / "a.py").write_text("guard()\n")
    (outside / "plan.md").write_text("guard()\n")
    (run / "evidence" / "test.out").write_text("guard()\n")
    (tmp_path / "secret.txt").write_text("guard()\n")
    (root / "link.py").symlink_to(tmp_path / "secret.txt")
    return root, outside, run


def test_only_quotes_inside_the_reviewed_directories_reach_the_worker(review):
    """Reviewer output is untrusted: a quote from a file outside the given roots proves nothing."""
    root, outside, run = review
    findings = (
        _finding("a.py", "a.py"),
        _finding("a.py", str(outside / "plan.md")),
        _finding("a.py", str(run / "evidence" / "test.out")),
        _finding("a.py", "../secret.txt"),
        _finding("a.py", "link.py"),
        _finding("b.py", "a.py", "cleanup()"),
    )
    target = ReviewTarget("Review.", str(root), (str(outside),), check_root=str(run))
    result = withhold_unverified(ReviewResult(findings, SecurityLens(None, ("x",), "e")), target)
    assert result.findings == findings[:3]
    assert result.withheld == (
        "a.py:1 (../secret.txt is not a file in the reviewed directories)",
        "a.py:1 (link.py is not a file in the reviewed directories)",
        "b.py:1 (quote is absent from a.py)",
    )


def test_the_security_lens_finding_is_never_withheld_and_keeps_its_index(review):
    """A security defect with a sloppy quote still reaches the worker, at its renumbered row."""
    root, _, _ = review
    findings = (_finding("x.py", "a.py", "absent"), _finding("y.py", "a.py", "absent"))
    target = ReviewTarget("Review.", str(root))
    lens = SecurityLens(2, ("x",), "e")
    result = withhold_unverified(ReviewResult(findings, lens), target)
    assert result.findings == findings[1:]
    assert result.security_lens.finding == 1
    assert result.withheld == ("x.py:1 (quote is absent from a.py)",)


SEGMENT = st.text(alphabet="abcdefghijklmnopqrstuvwxyz0123456789_-", min_size=1, max_size=10)


@st.composite
def _dot_segment_inside_path(draw: st.DrawFn) -> str:
    parts = draw(st.lists(SEGMENT, min_size=1, max_size=4))
    decorated: list[str] = []
    if draw(st.booleans()):
        decorated.append(".")
    for segment in parts:
        if draw(st.booleans()):
            detour = draw(SEGMENT)
            decorated.extend((detour, ".."))
        decorated.append(segment)
        if draw(st.booleans()):
            decorated.append(".")
    return "/".join(decorated)


@given(rel=_dot_segment_inside_path())
@example(rel="./a.py")
@example(rel="b/../a.py")
def test_finding_locations_inside_root_normalize_across_dot_segments(rel: str) -> None:
    """Escaping bug: dot-segment finding locations refused the whole round."""
    base = Path("/tmp/review-root")
    assert _file(rel) == rel
    normalized = _inside(rel, base)
    assert normalized is not None
    assert not normalized.startswith("/")
    assert all(part not in {"", ".", ".."} for part in normalized.split("/"))
    assert Path(os.path.normpath(base / rel)) == base / normalized


@given(
    depth=st.integers(min_value=0, max_value=3),
    extra_up=st.integers(min_value=1, max_value=4),
    tail=st.lists(SEGMENT, min_size=1, max_size=3),
)
@example(depth=0, extra_up=1, tail=["a.py"])
def test_finding_locations_escaping_root_return_none(
    depth: int, extra_up: int, tail: list[str]
) -> None:
    """Any lexical traversal past the review root must be rejected by _inside."""
    base = Path("/tmp/review-root")
    prefix = ["d"] * depth + [".."] * (depth + extra_up)
    escaping = "/".join([*prefix, *tail])
    assert _inside(escaping, base) is None
    assert _inside("/etc/hosts", base) is None
    assert _inside("a.py/..", base) is None


def test_withhold_unverified_normalizes_inside_and_withholds_outside(review) -> None:
    """End-to-end check: inside locations normalize to relative paths, outside are withheld."""
    root, _, _ = review
    inside = ("./a.py", "b/../a.py", str(root.resolve() / "a.py"))
    outside = ("../a.py", "/etc/hosts", "a.py/..")
    findings = tuple(_finding(file, "a.py") for file in inside + outside)
    target = ReviewTarget("Review.", str(root))
    result = withhold_unverified(ReviewResult(findings, SecurityLens(None, ("x",), "e")), target)
    assert [finding.file for finding in result.findings] == ["a.py"] * 3
    assert result.withheld == tuple(
        f"{file}:1 (file is outside the review root)" for file in outside
    )


def test_a_security_lens_finding_outside_the_root_fails_the_round(review):
    """The Security Lens finding is never set aside, so its outside location refuses the result."""
    root, _, _ = review
    findings = (_finding("a.py", "a.py"), _finding("../a.py", "a.py"))
    target = ReviewTarget("Review.", str(root))
    with pytest.raises(CrossToolReviewError, match="inside the review root") as raised:
        withhold_unverified(ReviewResult(findings, SecurityLens(2, ("x",), "e")), target)
    assert raised.value.category == "INVALID_REVIEWER_JSON"


def test_a_symlinked_evidence_directory_verifies_nothing(review, tmp_path):
    """The checker writes its run root, so an evidence link to / would verify any quote."""
    root, _, run = review
    linked = tmp_path / "linked"
    (linked / "evidence").parent.mkdir()
    (linked / "evidence").symlink_to(tmp_path, target_is_directory=True)
    finding = _finding("a.py", str(tmp_path / "secret.txt"))
    target = ReviewTarget("Review.", str(root), check_root=str(linked))
    result = withhold_unverified(ReviewResult((finding,), SecurityLens(None, ("x",), "e")), target)
    assert result.findings == ()
    assert result.withheld == (
        f"a.py:1 ({tmp_path / 'secret.txt'} is not a file in the reviewed directories)",
    )


def test_a_relative_evidence_citation_names_the_check_runs_saved_output(review):
    """Escaping bug: the diff check withheld valid findings citing evidence/<file>, because the
    path resolved against the reviewed checkout. A path leaving evidence/ still proves nothing."""
    root, _, run = review
    findings = (_finding("a.py", "evidence/test.out"), _finding("a.py", "evidence/../../repo/a.py"))
    target = ReviewTarget("Review.", str(root), check_root=str(run))
    result = withhold_unverified(ReviewResult(findings, SecurityLens(None, ("x",), "e")), target)
    assert result.findings == findings[:1]
    assert result.withheld == (
        "a.py:1 (evidence/../../repo/a.py is not a file in the reviewed directories)",
    )
