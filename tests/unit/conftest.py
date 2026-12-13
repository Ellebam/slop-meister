"""Unit tests must replace process boundaries with in-process fakes."""

import _posixsubprocess
import os
import sqlite3
import subprocess

import pytest


@pytest.fixture(autouse=True)
def no_processes(monkeypatch):
    def forbidden(*args, **kwargs):
        pytest.fail("unit test attempted to launch a process; use tests/integration")

    monkeypatch.setattr(subprocess, "Popen", forbidden)
    monkeypatch.setattr(subprocess, "_fork_exec", forbidden)
    monkeypatch.setattr(_posixsubprocess, "fork_exec", forbidden)
    for name in ("fork", "forkpty", "execv", "execve", "posix_spawn", "posix_spawnp", "system"):
        monkeypatch.setattr(os, name, forbidden)


@pytest.fixture(autouse=True)
def no_disk_sync(monkeypatch):
    """Disk syncs wait on the runner storage, so a slow disk would trip the unit phase limit."""
    connect = sqlite3.connect

    def unsynced(*args, **kwargs):
        database = connect(*args, **kwargs)
        database.execute("PRAGMA synchronous=OFF")
        return database

    monkeypatch.setattr(sqlite3, "connect", unsynced)
    monkeypatch.setattr(os, "fsync", lambda fd: None)


# The slowest honest unit phase measured 0.7 s on a loaded runner.
PHASE_LIMIT_SECONDS = 3.0


@pytest.hookimpl(wrapper=True)
def pytest_runtest_makereport(item, call):
    """A passing unit phase that waited is failed, because pytest-timeout only stops a hang."""
    report = yield
    if report.passed and call.duration > PHASE_LIMIT_SECONDS:
        report.outcome = "failed"
        report.longrepr = (
            f"unit test {call.when} took {call.duration:.1f} s, "
            f"over the {PHASE_LIMIT_SECONDS:g} s limit. Look for a join, sleep or timeout "
            "in the test support it uses and make that end at once, or move a test "
            "that needs real time to tests/integration."
        )
    return report
