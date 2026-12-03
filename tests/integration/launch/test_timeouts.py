"""Run a real stuck probe, then recover normally after fixing that executable."""

import shlex
import subprocess

import pytest

from slopmeister.launch import workspace
from slopmeister.launch.model import Stop


def test_git_probe_deadline_kills_the_child_and_reports_its_name(monkeypatch, tmp_path):
    binary, ready = tmp_path / "git", tmp_path / "ready"
    # A shell stand-in starts inside the 2 s probe deadline even on a loaded host, unlike Python.
    binary.write_text(f"#!/bin/sh\n: > {shlex.quote(str(ready))}\nexec /bin/sleep 30\n")
    binary.chmod(0o755)
    monkeypatch.setenv("PATH", str(tmp_path))
    original = subprocess.run

    def quick(argv, **options):
        seconds = 2 if options.get("timeout") else 5
        return original(argv, **{**options, "timeout": seconds})

    monkeypatch.setattr(subprocess, "run", quick)
    with pytest.raises(Stop, match="git workspace inspection timed out"):
        workspace.git(tmp_path, "rev-parse", "HEAD")
    assert ready.exists(), "the stuck executable was never reached"
    binary.write_text("#!/bin/sh\necho recovered\n")
    assert workspace.git(tmp_path, "rev-parse", "HEAD").stdout.strip() == "recovered"
