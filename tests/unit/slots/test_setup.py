"""Slot setup and Compose readiness."""

import json
import subprocess
import time

import pytest

from slopmeister.errors import SlopmeisterError
from slopmeister.slots import allocation, compose, up
from tests.support.slot_claims import claim


def test_setup_refuses_launcher_override_that_skips_preparation(tmp_path, monkeypatch):
    monkeypatch.setenv("SLOT_LAUNCHER", "must-not-run")
    live = allocation.Live("scratch", 1, "scratch-one", tmp_path / "checkout")
    data = tmp_path / "state"
    data.mkdir()
    (data / allocation.ALLOCATION).write_text("SLOT=1\n")
    claim = allocation.Claim(live, data, None, {})
    request = up.Request(str(tmp_path), "scratch", "scratch-one", "", [])
    monkeypatch.setattr(allocation, "definition", lambda target: {"setup": ["task", "setup:slot"]})
    with pytest.raises(SlopmeisterError, match="SLOT_LAUNCHER cannot prepare"):
        up._handoff(request, tmp_path, claim)


def test_compose_waits_for_health_after_a_successful_initializer_exits(tmp_path, monkeypatch):
    item = claim(tmp_path / "checkout", tmp_path / "state")
    item.compose.parent.mkdir(parents=True)
    item.compose.write_text("services: {}\n")
    monkeypatch.setattr(
        allocation,
        "compose",
        lambda argv, **kwargs: subprocess.CompletedProcess(argv, 1, "", "initializer exited (0)"),
    )
    readiness = iter([False, True])
    monkeypatch.setattr(compose, "_compose_ready", lambda prefix: next(readiness))
    sleeps = []
    monkeypatch.setattr(time, "sleep", sleeps.append)
    compose._compose_up(item)
    assert sleeps == [1]


def test_compose_failure_keeps_the_original_pull_diagnostic(tmp_path, monkeypatch):
    item = claim(tmp_path / "checkout", tmp_path / "state")
    item.compose.parent.mkdir(parents=True)
    item.compose.write_text("services: {}\n")

    def compose_call(argv, **kwargs):
        if "up" in argv:
            return subprocess.CompletedProcess(argv, 1, "", "pull access denied for img")
        return subprocess.CompletedProcess(argv, 0, "api\n" if "config" in argv else "", "")

    monkeypatch.setattr(allocation, "compose", compose_call)
    monkeypatch.setattr(
        subprocess, "run", lambda argv, **kwargs: subprocess.CompletedProcess(argv, 0)
    )
    with pytest.raises(SlopmeisterError, match="pull access denied for img"):
        compose._compose_up(item)


@pytest.mark.parametrize("state", ["created", "dead", "paused", "removing"])
def test_compose_does_not_wait_for_containers_that_cannot_start(monkeypatch, state):
    def compose_call(argv, **kwargs):
        output = "api\n" if "config" in argv else json.dumps({"Service": "api", "State": state})
        return subprocess.CompletedProcess(argv, 0, output, "")

    monkeypatch.setattr(allocation, "compose", compose_call)
    with pytest.raises(SlopmeisterError, match="api failed readiness"):
        compose._compose_ready(["-p", "scratch-slot1"])
