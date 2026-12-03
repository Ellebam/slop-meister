"""A hung diagnostic diff still ends the render check with a named error."""

import importlib
import subprocess

import pytest

from slopmeister.errors import SlopmeisterError

build = importlib.import_module("slopmeister.render.build")


def test_stale_render_diff_timeout(monkeypatch, tmp_path):
    monkeypatch.setattr(build, "build", lambda out, root: out.mkdir())

    def stuck(argv, **options):
        assert argv[0] == "diff"
        raise subprocess.TimeoutExpired(argv, options.get("timeout", 0))

    monkeypatch.setattr(subprocess, "run", stuck)
    with pytest.raises(SlopmeisterError, match="diff render inspection timed out"):
        build._check(tmp_path, tmp_path / "absent")
