"""Vault integration tests."""

import os


def subprocess_env() -> dict[str, str]:
    """Keep caller secrets out of fixture values while preserving child cleanup."""
    names = ("PATH", "HOME", "TMPDIR", "SLOPMEISTER_TEST_ROOT")
    return {name: os.environ[name] for name in names if name in os.environ}
