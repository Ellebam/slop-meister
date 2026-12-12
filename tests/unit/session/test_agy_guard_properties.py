"""Property-based tests for the agy shell command guard parser."""

from hypothesis import example, given
from hypothesis import strategies as st

from slopmeister.session import agy_guard

IDENT = st.text(
    alphabet="ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz_", min_size=1, max_size=8
)
SAFE_VALUE = st.text(alphabet="abcdefghijklmnopqrstuvwxyz0123456789_./:-", min_size=0, max_size=10)
SHELL_NAME = st.sampled_from(agy_guard.SHELLS)
CMD_OPTION = st.sampled_from(("-c", "-lc", "-ec", "-xc"))
KEYWORD = st.sampled_from(("env", "if", "then", "do", "time", "!", "{"))
REDIRECT = st.sampled_from(("&>/dev/null", "2>&1", ">/tmp/out", "1>/dev/null"))


@st.composite
def _assignment(draw: st.DrawFn) -> str:
    name = draw(IDENT)
    value = draw(SAFE_VALUE)
    quote = draw(st.sampled_from(("", '"', "'")))
    return f"{name}={quote}{value}{quote}"


@given(
    assignments=st.lists(_assignment(), min_size=0, max_size=3),
    keywords=st.lists(KEYWORD, min_size=0, max_size=2),
    redirect=st.one_of(st.none(), REDIRECT),
)
@example(assignments=['A="1"'], keywords=[], redirect="&>/dev/null")
@example(assignments=["FOO='a b'"], keywords=["env"], redirect=None)
def test_wrapped_git_push_is_always_matched_by_guard_scanner(
    assignments: list[str], keywords: list[str], redirect: str | None
) -> None:
    """Escaping bugs (3a13ee2f, a9274dca): quoted assignments and &> hid git push."""
    parts = [*keywords, *assignments, "git", "push", "origin", "main"]
    if redirect:
        parts.append(redirect)
    commands = agy_guard._read(" ".join(parts))
    assert any(agy_guard._matches("git push", cmd) for cmd in commands), commands


@given(
    shell=SHELL_NAME,
    option=CMD_OPTION,
    extra_flag=st.sampled_from(("", "-e", "--", "-u")),
)
@example(shell="sh", option="-lc", extra_flag="--")
def test_inline_shell_command_wrappers_extract_inner_denied_command(
    shell: str, option: str, extra_flag: str
) -> None:
    """Escaping bug (3a13ee2f): combined -lc or sibling options bypassed sh -c extraction."""
    flags = f"{option} {extra_flag}".strip()
    line = f'{shell} {flags} "git push --force"'
    commands = agy_guard._read(line)
    assert any(agy_guard._matches("git push", cmd) for cmd in commands), commands


@given(pattern=st.text(alphabet="abcdefghijklmnopqrstuvwxyz0123456789_*?", min_size=1, max_size=8))
@example(pattern="foo")
def test_case_pattern_inside_substitution_does_not_hide_command(pattern: str) -> None:
    """Escaping bug (3a13ee2f): a case pattern's ')' inside $(...) ended substitution early."""
    line = f"echo $(case x in {pattern}) git push ;; esac)"
    commands = agy_guard._read(line)
    assert any(agy_guard._matches("git push", cmd) for cmd in commands), commands


@given(
    text=st.text(
        alphabet=st.sampled_from("abc123 '\"\\$`();|&<>\n\t={}"),
        min_size=0,
        max_size=80,
    )
)
def test_arbitrary_shell_syntax_never_crashes_scanner(text: str) -> None:
    """Untrusted shell commands with unbalanced quotes or escapes must parse cleanly."""
    try:
        commands = agy_guard._read(text)
    except RecursionError:
        # Deeply nested substitutions are explicitly caught and denied by agy_guard.decide.
        return
    assert isinstance(commands, list)
    assert all(isinstance(item, str) for item in commands)
