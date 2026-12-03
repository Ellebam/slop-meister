"""A failed claim transport says what the child printed, without credentials."""

import sys

import pytest

from slopmeister.claims import github


def test_failed_command_carries_the_first_stderr_line():
    """Bug: a bare exit code hid why git or gh failed."""
    script = "import sys; sys.stderr.write('HTTP 401: Bad credentials\\nhint\\n'); sys.exit(1)"
    with pytest.raises(ValueError) as error:
        github.command([sys.executable, "-c", script])
    assert str(error.value).endswith("operation failed (1): HTTP 401: Bad credentials")
