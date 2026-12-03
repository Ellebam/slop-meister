from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parents[2]


def run(*args, answers=""):
    return subprocess.run(
        [str(ROOT / "bin/slopmeister"), "plots", *args],
        input=answers,
        text=True,
        capture_output=True,
        timeout=10,
    )
