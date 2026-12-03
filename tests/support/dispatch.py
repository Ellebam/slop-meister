from pathlib import Path
import subprocess

from tests.integration.launch.helpers import ROOT


def _run(world, *args, **extra):
    state = str(world.root / "dispatch")
    env = dict(world.env, DISPATCH_NO_LAUNCH="1", DISPATCH_STATE_DIR=state, **extra)
    return subprocess.run(
        ["task", "dispatch", "--", *args],
        cwd=ROOT,
        env=env,
        capture_output=True,
        text=True,
        timeout=60,
    )


def _reported(output, label):
    return Path(next(line.split(": ", 1)[1] for line in output.splitlines() if label in line))
