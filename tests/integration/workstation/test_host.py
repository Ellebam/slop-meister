"""The doctor's per-system reads, answered by fake programs. Each names the bug it prevents."""

import pytest

from slopmeister.workstation import host
from tests.support.fakes import fake_binary, path_with

SYSTEMCTL = 'case "$2" in is-active) echo {active};; is-enabled) echo {enabled};; esac'


REPAIR = "systemctl --user enable --now claude-remote-control.service"


@pytest.mark.parametrize(
    ("active", "enabled", "expected"),
    [
        ("active", "enabled", "ok"),
        ("inactive", "enabled", "problem"),
        ("active", "disabled", "problem"),
        ("inactive", "not-found", "problem"),
    ],
)
def test_the_unit_must_run_now_and_start_at_boot(tmp_path, monkeypatch, active, enabled, expected):
    """Bug: a running but disabled unit reads ok, and the phone loses the machine at a reboot."""
    fake_binary(tmp_path, "systemctl", SYSTEMCTL.format(active=active, enabled=enabled))
    monkeypatch.setenv("PATH", path_with(tmp_path))
    found = host._unit()
    assert (found.name, found.status) == ("systemd:claude-remote-control", expected)
    assert found.evidence == f"{active}, {enabled}"
    # The installer skips an unchanged unit, so the result itself must say how to repair it.
    assert REPAIR in found.fix


def test_a_missing_systemctl_is_unknown(tmp_path, monkeypatch):
    """Bug: a doctor that cannot ask systemd reports the phone route as ok."""
    monkeypatch.setenv("PATH", str(tmp_path))
    assert host._unit().status == "unknown"
    assert host._linger().status == "unknown"


@pytest.mark.parametrize(
    ("script", "expected"),
    [("echo yes", "ok"), ("echo no", "problem"), ("echo 'no such user' >&2; exit 1", "unknown")],
)
def test_lingering_is_read_from_loginctl(tmp_path, monkeypatch, script, expected):
    """Bug: a unit that runs now and stops at logout reads ok."""
    fake_binary(tmp_path, "loginctl", script)
    monkeypatch.setenv("PATH", path_with(tmp_path))
    found = host._linger()
    assert found.status == expected and "loginctl enable-linger" in found.fix


def test_healthy_words_from_a_failed_systemctl_are_not_ok(tmp_path, monkeypatch):
    """Bug: systemctl prints active and enabled but exits with an error, and the unit reads ok."""
    fake_binary(tmp_path, "systemctl", SYSTEMCTL.format(active="active", enabled="enabled; exit 1"))
    monkeypatch.setenv("PATH", path_with(tmp_path))
    found = host._unit()
    assert found.status == "problem" and found.evidence == "active, enabled (exit 1)"
