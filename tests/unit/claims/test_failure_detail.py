"""A failed claim transport says what the child printed, without credentials."""

from slopmeister.claims import github


def test_detail_is_the_first_line_bounded_printable_and_without_credentials():
    """Bug: a token in a remote URL reached the launcher output and its logs."""
    stderr = "\nfatal: unable to access 'https://user:token@host/x.git/': 403\x1b[0m\nsecond line\n"
    assert github.detail(stderr) == ": fatal: unable to access 'https://host/x.git/': 403?[0m"
    assert github.detail("x" * 500) == ": " + "x" * github.DETAIL_LIMIT
    assert github.detail(" \n") == ""
    assert github.detail("see https://u:p@ss@host/a@b") == ": see https://host/a@b"
