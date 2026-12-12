"""Property-based tests for plot-source style and @-import parsing."""

from pathlib import Path
import tempfile

from hypothesis import example, given
from hypothesis import strategies as st

from slopmeister.quality import style

SAFE_WORD = st.text(alphabet="abcdefghijklmnopqrstuvwxyz0123456789._/-", min_size=1, max_size=10)


@given(prefix=SAFE_WORD, token=SAFE_WORD, suffix=SAFE_WORD)
@example(prefix="use", token="user", suffix="here")
def test_bare_at_token_outside_code_spans_is_flagged_and_backticked_is_allowed(
    prefix: str, token: str, suffix: str
) -> None:
    """Claude treats bare @tokens as file imports; backticked `@token` must pass."""
    bare_line = f"{prefix} @{token} {suffix}"
    assert style.AT_TOKEN.search(style.CODE_SPAN.sub("", bare_line)) is not None
    quoted_line = f"{prefix} `@{token}` {suffix}"
    assert style.AT_TOKEN.search(style.CODE_SPAN.sub("", quoted_line)) is None


@given(left=SAFE_WORD, mark=st.sampled_from(("—", ";")), right=SAFE_WORD)
@example(left="alpha", mark="—", right="beta")
@example(left="alpha", mark=";", right="beta")
def test_em_dash_and_semicolon_are_flagged_only_outside_code(
    left: str, mark: str, right: str
) -> None:
    assert style._punctuation(f"{left} {mark} {right}") is True
    assert style._punctuation(f"`{left} {mark} {right}`") is False


def test_findings_reports_plot_style_and_at_token_violations() -> None:
    with tempfile.TemporaryDirectory() as folder:
        root = Path(folder)
        target = root / "plots" / "demo" / "plot.md"
        target.parent.mkdir(parents=True)
        target.write_text("use @user here; also — dash\n")
        flagged = style.findings(root)
        assert any("@token outside backticks" in item for item in flagged)
        assert any("em dash or a mid-sentence semicolon" in item for item in flagged)

        target.write_text("use `@user` here and `a; b` clean\n")
        assert style.findings(root) == []
