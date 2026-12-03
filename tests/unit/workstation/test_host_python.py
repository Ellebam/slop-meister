"""The doctor's fixed Python check. Each names the bug that escapes without it."""

import pytest

from slopmeister.workstation import doctor

PATHS = ("/opt/homebrew/bin/python3.14", "/usr/local/bin/python3.14", "/usr/bin/python3.14")


@pytest.mark.parametrize("platform", ["linux", "darwin"])
def test_missing_fixed_python_cannot_be_hidden_by_path(monkeypatch, platform):
    monkeypatch.setenv("SLOPMEISTER_PLATFORM", platform)
    monkeypatch.setattr(doctor.host.os, "access", lambda *args: False)
    monkeypatch.setattr(doctor.shutil, "which", lambda name: "/untrusted/bin/" + name)
    monkeypatch.setattr(doctor.host, "run", lambda *args: pytest.fail("missing Python ran"))
    found = doctor.host.python(doctor.SYSTEM_INSTALL)
    assert found.name == "tool:python3.14" and found.status == "problem"
    assert all(path in found.evidence for path in PATHS)
    expected = doctor.SYSTEM_INSTALL if platform == "linux" else "brew install python@3.14"
    assert expected in found.fix


@pytest.mark.parametrize(
    "selected,reply,status",
    [
        (0, (0, "Python 3.14.2"), "ok"),
        (1, (0, "Python 3.14.2"), "ok"),
        (2, (0, "Python 3.14.2"), "ok"),
        (2, (1, "version failed"), "problem"),
        (2, (None, "probe timed out"), "problem"),
        (2, (0, "Python 3.13.10"), "problem"),
    ],
)
def test_python_reports_the_first_executable_and_its_version(monkeypatch, selected, reply, status):
    monkeypatch.setattr(doctor.host.os, "access", lambda path, mode: path in PATHS[selected:])
    calls = []
    monkeypatch.setattr(doctor.host, "run", lambda *args: calls.append(args) or reply)
    found = doctor.host.python(doctor.SYSTEM_INSTALL)
    assert calls == [(PATHS[selected], "--version")]
    assert found.status == status and PATHS[selected] in found.evidence
    assert reply[1] in found.evidence
