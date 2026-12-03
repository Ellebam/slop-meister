"""Check-limit configuration reaches the job boundary before its command starts."""

import io
from unittest.mock import Mock

import pytest

from slopmeister.check import jobs
from slopmeister.errors import UsageError


@pytest.mark.parametrize(("value", "expected"), [(None, 600), ("900", 900)])
def test_check_limit_reaches_the_waiter(tmp_path, monkeypatch, value, expected):
    monkeypatch.delenv("SLOPMEISTER_CHECK_TIMEOUT_SECONDS", raising=False)
    if value is not None:
        monkeypatch.setenv("SLOPMEISTER_CHECK_TIMEOUT_SECONDS", value)
    process = Mock()
    process.wait.return_value = 0
    monkeypatch.setattr(jobs.subprocess, "Popen", Mock(return_value=process))
    wait = Mock(return_value=True)
    monkeypatch.setattr(jobs, "wait_unreaped", wait)
    context = jobs.Context(tmp_path, tmp_path)
    launch = jobs.Launch(jobs.Check("test", ("unused",)), {}, io.StringIO())
    assert jobs._run_child(launch, context) == 0
    wait.assert_called_once_with(process, expected, context.cancelled)


@pytest.mark.parametrize("value", ["bad", "0", "-1", "0.2"])
def test_invalid_check_limit_refuses_before_command_start(tmp_path, monkeypatch, value):
    monkeypatch.setenv("SLOPMEISTER_CHECK_TIMEOUT_SECONDS", value)
    spawn = Mock(side_effect=AssertionError("the command must not start"))
    monkeypatch.setattr(jobs.subprocess, "Popen", spawn)
    launch = jobs.Launch(jobs.Check("test", ("unused",)), {}, io.StringIO())
    with pytest.raises(UsageError, match="SLOPMEISTER_CHECK_TIMEOUT_SECONDS.*positive integer"):
        jobs._run_child(launch, jobs.Context(tmp_path, tmp_path))
    spawn.assert_not_called()
