"""The refusing stand-ins that keep an integration test away from the host's signed-in tools."""

import os
from pathlib import Path
import re
import subprocess
import sys
import warnings

import pytest

from tests.conftest import HOST_TOOLS, REACHED_STATUS

INNER = "SLOPMEISTER_TEST_REACHES_A_HOST_TOOL"
INNER_WARNING = "warning from the inner test"


@pytest.mark.parametrize("tool", HOST_TOOLS)
def test_a_test_without_its_own_stand_in_reaches_the_refusing_one(tool, no_host_tools, request):
    """A test that forgot its fake would otherwise call the host's tool with the real account.

    The record names the test that started the call, because a late call of a background process
    fails a later test.
    """
    done = subprocess.run([tool, "api", "user"], capture_output=True, text=True, check=False)
    assert done.returncode == REACHED_STATUS and done.stdout == ""
    assert f"TEST REACHED HOST TOOL {tool}" in done.stderr
    assert no_host_tools.read_text() == f"{tool} api user, from {request.node.nodeid} (call)\n"
    no_host_tools.unlink()  # The record fails a test at teardown, and this reach is the subject.


def test_a_reach_fails_the_test_even_when_the_product_ignores_the_refusal():
    """A product that survives a failed tool call would hide the reach, so the record decides."""
    if os.environ.get(INNER):
        warnings.warn(INNER_WARNING, stacklevel=1)
        subprocess.run(["gh", "api", "user"], capture_output=True, check=False)
        return
    done = subprocess.run(
        [sys.executable, "-m", "pytest", "-q", "-p", "no:cacheprovider", "-n", "0",
         "-W", "always::UserWarning",
         f"{__file__}::{test_a_reach_fails_the_test_even_when_the_product_ignores_the_refusal.__name__}"],
        cwd=Path(__file__).resolve().parents[3], env=dict(os.environ, **{INNER: "1"}),
        capture_output=True, text=True, check=False, timeout=50,
    )  # fmt: skip
    assert done.returncode == 1, done.stdout + done.stderr
    assert "reached a host tool without a stand-in: gh api user" in done.stdout
    assert f"UserWarning: {INNER_WARNING}" in done.stdout
    summary = done.stdout.splitlines()[-1]
    counts = set(re.findall(r"\b(\d+) (passed|errors?)\b", summary))
    assert counts == {("1", "passed"), ("1", "error")}, summary
