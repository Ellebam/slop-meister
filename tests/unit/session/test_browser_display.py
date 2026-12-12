"""Private X display startup, error reporting and teardown on monitorless Linux desktops."""

from pathlib import Path
import subprocess

import pytest

from slopmeister.session import browser_display as display
from slopmeister.session import browser_runtime as runtime
from slopmeister.session import browser_state as state
from tests.support.browser import commands

URL = "https://example.com/login"


def states(tmp_path):
    return sorted(tmp_path.glob(state.PREFIX + "*"))


@pytest.mark.parametrize(
    ("platform", "monitors", "expected"),
    [
        ("linux", (0, "Monitors: 0\n"), True),
        ("linux", (0, "Monitors: 1\n 0: +*XWAYLAND0 1920/0x1080/0+0+0  XWAYLAND0\n"), False),
        ("linux", (1, "Can't open display\n"), False),
        ("linux", None, False),
        ("darwin", (0, "Monitors: 0\n"), False),
    ],
)
def test_only_a_desktop_with_zero_monitors_counts_as_monitorless(
    monkeypatch, platform, monitors, expected
):
    monkeypatch.setattr(display.sys, "platform", platform)
    monkeypatch.setattr(
        display.shutil, "which", lambda name: None if monitors is None else f"/usr/bin/{name}"
    )
    reply = monitors or (0, "")
    monkeypatch.setattr(
        display.subprocess,
        "run",
        lambda argv, **_: subprocess.CompletedProcess(argv, reply[0], reply[1], ""),
    )
    assert display.monitorless() is expected


@pytest.fixture
def screen(chrome, monkeypatch, tmp_path):
    """A display unit that reports its number at once, with no real X server."""
    sockets = tmp_path / "x11"
    sockets.mkdir()
    (sockets / "X7").touch()
    monkeypatch.setattr(display, "X_SOCKETS", sockets)
    monkeypatch.setattr(display.shutil, "which", lambda name: f"/usr/bin/{name}")
    real = chrome.run

    def run(argv, **options):
        if str(argv[0]).endswith("systemd-run"):
            Path(argv[-1]).write_text(":7\n")
        return real(argv, **options)

    monkeypatch.setattr(runtime.subprocess, "run", run)
    monkeypatch.setattr(display, "monitorless", lambda: True)
    monkeypatch.setenv("WAYLAND_DISPLAY", "wayland-0")
    return chrome


def test_private_display_runs_the_profile_chrome_in_an_owner_only_x_display_without_tcp(screen):
    runtime.start(URL, "test", private_display=True)
    folder = state.RUNTIME / "test/display"
    unit, _ = screen.units[0]
    assert unit[:5] == [
        "/usr/bin/systemd-run", "--user", "--collect", "--quiet", "--unit=slopmeister-browser-test"
    ]  # fmt: skip
    assert "--property=RuntimeMaxSec=1800" in unit
    assert f"--property=StandardError=file:{folder / 'stderr'}" in unit
    assert unit[unit.index("/usr/bin/env") : unit.index("/bin/sh")] == [
        "/usr/bin/env", "-u", "WAYLAND_DISPLAY", "/usr/bin/xvfb-run", "-a", "-e", "/dev/stderr",
        "-f", str(folder / "xauth"), "-s", "-screen 0 1920x1080x24 -nolisten tcp",
    ]  # fmt: skip
    guard = f'[ -S "{display.X_SOCKETS}/X${{DISPLAY#:}}" ]'
    assert unit[unit.index("/bin/sh") :] == [
        "/bin/sh", "-c", f'{guard} && echo "$DISPLAY" > "$0" && exec sleep infinity',
        str(folder / "number"),
    ]  # fmt: skip
    assert folder.stat().st_mode & 0o777 == 0o700
    env = screen.calls[1][1]["env"]
    assert env["DISPLAY"] == ":7" and env["XAUTHORITY"] == str(folder / "xauth")
    assert "WAYLAND_DISPLAY" not in env


def test_missing_private_display_tools_are_named_before_systemd_runs(screen, monkeypatch, tmp_path):
    monkeypatch.setattr(
        display.shutil, "which", lambda n: None if n in {"Xvfb", "xauth"} else f"/usr/bin/{n}"
    )
    with pytest.raises(ValueError, match="BROWSER_PREREQUISITE: .*missing Xvfb, xauth"):
        runtime.start(URL, "test", private_display=True)
    assert screen.units == [] and states(tmp_path) == []


def test_failed_systemd_run_names_its_error_without_stop_masking(screen, monkeypatch, tmp_path):
    screen.unit_codes["is-active"] = 1
    real = screen.run

    def run(argv, **options):
        if str(argv[0]).endswith("systemd-run"):
            screen.units.append((argv, options))
            return subprocess.CompletedProcess(argv, 1, "", "Failed to connect to bus\n")
        return real(argv, **options)

    monkeypatch.setattr(runtime.subprocess, "run", run)
    with pytest.raises(ValueError, match="BROWSER_DISPLAY_FAILED: Failed to connect.*closed"):
        runtime.start(URL, "test", private_display=True)
    assert len(screen.units) == 1 and not (state.RUNTIME / "test/display").exists()
    assert states(tmp_path) == []


def test_systemd_run_timeout_still_stops_and_retains_state_if_unconfirmed(
    screen, monkeypatch, tmp_path
):
    screen.unit_codes["is-active"] = 0
    real = screen.run

    def run(argv, **options):
        if str(argv[0]).endswith("systemd-run"):
            screen.units.append((argv, options))
            raise subprocess.TimeoutExpired(argv, 60)
        return real(argv, **options)

    monkeypatch.setattr(runtime.subprocess, "run", run)
    with pytest.raises(ValueError, match="BROWSER_DISPLAY_FAILED: systemd-run timed out.*retain"):
        runtime.start(URL, "test", private_display=True)
    assert [argv[2] for argv, _ in screen.units[1:3]] == ["stop", "is-active"]
    assert len(states(tmp_path)) == 1


def test_failed_display_unit_reports_its_stderr_cause_and_stops(screen, monkeypatch, tmp_path):
    monkeypatch.setattr(display, "X_SOCKETS", tmp_path / "absent")
    monkeypatch.setattr(display.time, "sleep", lambda _: None)
    real = screen.run

    def run(argv, **options):
        if str(argv[0]).endswith("systemd-run"):
            screen.units.append((argv, options))
            (state.RUNTIME / "test/display/stderr").write_text(
                "xauth:  file /tmp/xauth does not exist\nMESA-EGL: warning: card0\n"
                "(EE) Fatal server error:\n(EE) Unrecognized option: -bad\n"
            )
            return subprocess.CompletedProcess(argv, 0, "", "")
        return real(argv, **options)

    monkeypatch.setattr(runtime.subprocess, "run", run)
    with pytest.raises(ValueError, match="BROWSER_DISPLAY_FAILED: Unrecognized option: -bad"):
        runtime.start(URL, "test", private_display=True)
    assert [argv[2] for argv, _ in screen.units[-2:]] == ["stop", "is-active"]
    assert states(tmp_path) == []


def test_a_display_that_never_reports_is_stopped(screen, monkeypatch, tmp_path):
    monkeypatch.setattr(display, "X_SOCKETS", tmp_path / "absent")
    monkeypatch.setattr(display, "READY_SECONDS", 0)
    with pytest.raises(ValueError, match="BROWSER_DISPLAY_FAILED"):
        runtime.start(URL, "test", private_display=True)
    assert [argv[2] for argv, _ in screen.units[1:]] == ["stop", "is-active"]
    assert "open" not in commands(screen.calls) and states(tmp_path) == []


@pytest.mark.parametrize(("active", "closed"), [(3, True), (4, True), (0, False), (1, False)])
def test_the_last_close_stops_the_display_and_keeps_the_state_until_it_is_gone(
    screen, active, closed
):
    root = Path(runtime.start(URL, "test", private_display=True)["state"])
    screen.unit_codes["is-active"] = active
    if closed:
        assert runtime.close(root)["result"] == "BROWSER_CLOSED"
    else:
        with pytest.raises(ValueError, match="CLOSE_UNCONFIRMED"):
            runtime.close(root)
    assert [argv[2:4] for argv, _ in screen.units[1:]] == [
        ["stop", "slopmeister-browser-test"],
        ["is-active", "--quiet"],
    ]
    assert root.exists() is not closed


def test_the_display_stops_even_when_chrome_does_not_close(screen):
    root = Path(runtime.start(URL, "test", private_display=True)["state"])
    screen.replies["close"] = (1, "")
    with pytest.raises(ValueError, match="the profile's Chrome did not close"):
        runtime.close(root)
    assert [argv[2] for argv, _ in screen.units[1:]] == ["stop", "is-active"]
