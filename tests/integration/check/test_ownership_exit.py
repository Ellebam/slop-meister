"""Job cleanup tolerates exit during stop and still reports a surviving process."""

import io
from pathlib import Path
import signal
import subprocess
import sys

import pytest

from slopmeister.check import jobs, ownership


@pytest.fixture
def run_child(run_root):
    folder, _owner = ownership.new_run()
    child = subprocess.Popen(
        [sys.executable, "-c", "import time; time.sleep(30)"],
        env=jobs._environment(folder),
        start_new_session=True,
    )
    try:
        yield folder, child
    finally:
        if child.poll() is None:
            child.kill()
        child.wait(timeout=5)
        if folder.exists():
            ownership.remove(folder)


def exiting_stat_reader(child, observed):
    original = Path.read_text
    stat_path = Path(f"/proc/{child.pid}/stat")

    def read(path, *args, **kwargs):
        if path == stat_path and not observed:
            with path.open() as stream:
                child.terminate()
                child.wait(timeout=5)
                observed.append(child.returncode)
                return stream.read()
        return original(path, *args, **kwargs)

    return read


@pytest.mark.skipif(sys.platform != "linux", reason="Linux proc stat read exit race")
def test_job_cleanup_succeeds_when_a_target_exits_during_stop(run_child, monkeypatch):
    folder, child = run_child
    observed, stream = [], io.StringIO()
    original = ownership.stop_processes

    def stop(targets):
        assert any(pid == child.pid for pid, _birth in targets), "child never reached stop"
        monkeypatch.setattr(Path, "read_text", exiting_stat_reader(child, observed))
        return original(targets)

    monkeypatch.setattr(ownership, "stop_processes", stop)
    assert jobs._cleanup(folder, stream) is True, stream.getvalue()
    assert observed and child.poll() is not None
    assert not folder.exists()
    assert stream.getvalue() == ""


def test_job_cleanup_fails_and_keeps_owner_when_a_target_survives(run_child, monkeypatch):
    folder, child = run_child
    stream = io.StringIO()
    signalled = []
    monkeypatch.setattr(ownership, "STOP_GRACE", 0)

    def retain(pid, birth, signum):
        assert pid == child.pid and ownership.identity(pid) == birth
        signalled.append(signum)

    monkeypatch.setattr(ownership, "_signal", retain)
    assert jobs._cleanup(folder, stream) is False
    assert signalled == [signal.SIGTERM, signal.SIGKILL] and child.poll() is None
    assert f"still active: [{child.pid}]" in stream.getvalue()
    assert (folder / "owner.json").is_file()


def test_timeout_stop_failure_remains_a_reportable_result(tmp_path, monkeypatch):
    """Escaping bug: a stop error replaced the timeout row and aborted the gate."""
    monkeypatch.setenv("SLOPMEISTER_CHECK_TIMEOUT_SECONDS", "9")

    class TimedOut:
        pid = 123

    stream = io.StringIO()
    context = jobs.Context(tmp_path, tmp_path)
    monkeypatch.setattr(jobs.subprocess, "Popen", lambda *args, **kwargs: TimedOut())

    def timeout(*_args, **_kwargs):
        raise subprocess.TimeoutExpired("fixture", 9)

    def fail_stop(_process):
        raise RuntimeError("stuck")

    monkeypatch.setattr(jobs, "wait_unreaped", timeout)
    monkeypatch.setattr(jobs, "stop_group", fail_stop)
    subject = jobs.Check("timeout", ("true",))
    assert jobs._run_child(jobs.Launch(subject, {}, stream), context) == jobs.EXIT_TIMEOUT
    assert "cleanup failed: stuck" in stream.getvalue()
    assert "Check exceeded its 9-second execution limit." in stream.getvalue()
