"""No test reaches the live decision board, also from a fresh interpreter it starts."""

import socket
import subprocess
import sys

import pytest

from slopmeister.session import board


def test_no_test_can_reach_a_live_board_through_the_fallback_settings(tmp_path_factory):
    """Bug: a mutated route fell back to the host's settings and posted to the live board."""
    assert board.HOST_CONFIG.is_relative_to(tmp_path_factory.getbasetemp())
    assert not board.HOST_CONFIG.exists()
    live = "/run/decision-board/absent.sock"
    with pytest.raises(PermissionError, match="live decision board"):
        socket.socket(socket.AF_UNIX).connect(live)
    # A client in a fresh interpreter keeps the host's fallback, so its connect must fail as well.
    reach = f"import socket; socket.socket(socket.AF_UNIX).connect({live!r})"
    child = subprocess.run([sys.executable, "-c", reach], capture_output=True, text=True)
    assert "must not reach the live decision board" in child.stderr
