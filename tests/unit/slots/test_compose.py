"""Compose readiness waits only while a service is still starting."""

import json
import subprocess

import pytest

from slopmeister.errors import SlopmeisterError
from slopmeister.slots import allocation, compose
from tests.support.slot_claims import claim


def _stack(outcome, polls):
    """A stack whose one-shot exited first, so the wait fails and readiness decides."""

    def compose_call(argv, *, ok=True):
        if "up" in argv:
            return subprocess.CompletedProcess(argv, 1, "", "container init exited (0)\n")
        if "config" in argv:
            return subprocess.CompletedProcess(argv, 0, "db\ninit\n", "")
        polls.append(argv)
        settled = len(polls) > 2 or outcome == "unhealthy"
        health = outcome if settled and outcome != "init-failed" else "starting"
        rows = [
            {"Service": "db", "State": "running", "Health": health, "ExitCode": 0},
            {"Service": "init", "State": "exited", "Health": "", "ExitCode": 0},
        ]
        rows[1]["ExitCode"] = int(outcome == "init-failed")
        return subprocess.CompletedProcess(argv, 0, "\n".join(map(json.dumps, rows)), "")

    return compose_call


@pytest.fixture
def prepared(tmp_path, monkeypatch):
    (tmp_path / "docker").mkdir()
    (tmp_path / "docker/compose.yml").write_text("services: {}\n")
    (tmp_path / allocation.ALLOCATION).write_text("SLOT=1\n")
    (tmp_path / "state").mkdir()

    def logs(argv, **kwargs):
        kwargs["stdout"].write(b"init | startup marker\xff\n")
        return subprocess.CompletedProcess(argv, 0)

    monkeypatch.setattr(subprocess, "run", logs)
    return claim(tmp_path, tmp_path / "state")


@pytest.mark.parametrize("outcome", ["healthy", "starting", "unhealthy", "init-failed"])
def test_compose_wait_polls_only_a_starting_service_after_a_one_shot_exits(
    tmp_path, monkeypatch, outcome, prepared
):
    """Bug: --wait returned on the one-shot's exit while the database was still starting."""
    polls, sleeps = [], []
    monkeypatch.setattr(allocation, "compose", _stack(outcome, polls))
    clock = [0]

    def sleep(seconds):
        sleeps.append(seconds)
        clock[0] += seconds

    monkeypatch.setattr(compose.time, "sleep", sleep)
    monkeypatch.setattr(compose.time, "monotonic", lambda: clock[0])
    if outcome == "healthy":
        compose._compose_up(prepared)
        assert len(polls) == 3 and len(sleeps) == 2
        assert not list(tmp_path.glob("*.failed-*"))
        return
    with pytest.raises(SlopmeisterError, match="init exited"):
        compose._compose_up(prepared)
    # A failed service is final at once, a starting one gets the bounded wait.
    assert len(polls) == (61 if outcome == "starting" else 1)
    log = next(tmp_path.glob("scratch-one.failed-*/compose.log"))
    assert log.read_bytes() == b"init | startup marker\xff\n"
    assert log.stat().st_mode & 0o777 == 0o600
    assert log.parent.stat().st_mode & 0o777 == 0o700


@pytest.mark.parametrize("collection", ["ok", "exit", "timeout", "write"])
def test_start_command_failure_keeps_its_error_and_attempts_logs(
    tmp_path, monkeypatch, collection, prepared
):
    def fail(argv, **kwargs):
        raise SlopmeisterError("startup timed out")

    def logs(argv, **kwargs):
        kwargs["stdout"].write(b"db | partial log\n")
        if collection == "timeout":
            raise subprocess.TimeoutExpired(argv, 90)
        return subprocess.CompletedProcess(argv, int(collection == "exit"))

    monkeypatch.setattr(allocation, "compose", fail)
    monkeypatch.setattr(subprocess, "run", logs)
    evidence = tmp_path / "absent" if collection == "write" else None
    with pytest.raises(SlopmeisterError, match="startup timed out") as caught:
        compose._compose_up(prepared, evidence)
    assert "compose logs" in str(caught.value)
    if collection != "write":
        log = next(tmp_path.glob("scratch-one.failed-*/compose.log"))
        assert log.read_bytes() == b"db | partial log\n"
    assert ("could not save" in str(caught.value)) == (collection != "ok")
