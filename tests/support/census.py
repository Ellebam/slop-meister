"""Run the census against a disposable home."""

from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[2]


def invoke(home, *options):
    return subprocess.run(
        [
            sys.executable,
            "-m",
            "slopmeister",
            "context-census",
            "--since",
            "2026-10-03",
            "--until",
            "2026-11-08",
            "--home",
            str(home),
            "--plots",
            "sample",
            *options,
        ],
        cwd=ROOT,
        text=True,
        capture_output=True,
        check=False,
    )
