"""A timed-out inventory cannot report an empty clean repository."""

import subprocess

import pytest

from slopmeister.errors import SlopmeisterError
from slopmeister.quality import inventory


def test_git_inventory_timeout_is_a_named_failure(monkeypatch, tmp_path):
    (tmp_path / ".git").mkdir()

    def stuck(argv, **options):
        raise subprocess.TimeoutExpired(argv, options.get("timeout", 0))

    monkeypatch.setattr(subprocess, "run", stuck)
    with pytest.raises(SlopmeisterError, match="git ls-files inventory timed out"):
        inventory.committable(tmp_path)
