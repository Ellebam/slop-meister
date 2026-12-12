from pathlib import Path
import shutil
import subprocess

import pytest

from slopmeister.session import browser_state as state

HELPER = Path(__file__).resolve().parents[2] / "src/skills/browser-login/scripts/input.cjs"
FAST = Path(__file__).with_name("fast_timers.cjs")


def node(*arguments, payload=None, fast: bool | int = True):
    executable = shutil.which("node")
    if executable is None:
        pytest.fail("Browser consumer tests need Node on PATH")
    env = state.environment(state.TEMP_ROOT)
    if isinstance(fast, int) and not isinstance(fast, bool):
        env = {**env, "SLOPMEISTER_TEST_CLOCK_SPEED": str(fast)}
    preload = ("--require", str(FAST)) if fast else ()
    return subprocess.run(
        [executable, *preload, *arguments],
        input=payload,
        capture_output=True,
        text=True,
        timeout=10,
        env=env,
    )
