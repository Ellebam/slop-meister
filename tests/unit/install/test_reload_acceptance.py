"""A reload keeps the Hypergrowth acceptance a session launched with."""

import pytest

from slopmeister.install.reload import _same_acceptance


@pytest.mark.parametrize(
    ("current", "agreement", "same"),
    [
        ("by-risk", b"Hypergrowth acceptance for this plot is by-risk, as", True),
        ("proof", b"Hypergrowth acceptance for this plot is operator, as", False),
        ("by", b"Hypergrowth acceptance for this plot is by-risk, as", False),
        ("proof", b"Agent commit permission for this plot is allow.", True),
        ("live", b"Agent commit permission for this plot is allow.", False),
    ],
)
def test_reload_compares_with_the_launched_acceptance(current, agreement, same):
    """Bug: a reload widens a running session's acceptance, or refuses every session launched
    before the setting existed."""
    assert _same_acceptance(current, agreement) is same
