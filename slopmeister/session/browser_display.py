"""Detect a Linux desktop with no monitor, and give a profile's Chrome a private X display."""

import contextlib
import os
from pathlib import Path
import shutil
import subprocess
import sys
import time

from slopmeister.session.browser_state import SECONDS, environment

NO_MONITOR = (
    "BROWSER_NO_MONITOR: the desktop session has no monitor, so a Chrome started there opens no "
    "window. Start again with --private-display"
)
# Probes of the local desktop answer at once or not at all.
PROBE_SECONDS = 5
# The private display has no TCP listener, and its auth file lives in the owner-only state.
SCREEN = "-screen 0 1920x1080x24 -nolisten tcp"
# Systemd stops a display an interrupted session left behind, which ends its Chrome and frees the
# profile lock.
DISPLAY_SECONDS = 1800
READY_SECONDS = 20
# Systemctl is-active answers 3 for an inactive unit and 4 for a removed one. Any other answer,
# such as 1 when the user bus is unreachable, confirms nothing.
STOPPED = (3, 4)
X_SOCKETS = Path("/tmp/.X11-unix")
TOOLS = ("systemd-run", "systemctl", "xvfb-run", "Xvfb", "xauth")
CAUSE_LIMIT = 240
# xvfb-run prints the missing-file notice before creating a fresh auth file, and Xvfb logs EGL
# warnings without a render device even on a healthy display.
BENIGN = ("xauth:  file ", "MESA-EGL: warning:")
PRIORITY = ("(EE) ", "Unrecognized option:", "xvfb-run: error:", "Failed ", "Error:")


def probe(argv: list[str]) -> subprocess.CompletedProcess | None:
    found = shutil.which(argv[0])
    if found is None:
        return None
    env = {k: v for k, v in os.environ.items() if k in {"DISPLAY", "XAUTHORITY", "HOME"}}
    try:
        return subprocess.run(
            [found, *argv[1:]], capture_output=True, text=True, env=env, timeout=PROBE_SECONDS
        )
    except OSError, subprocess.TimeoutExpired:
        return None


def monitorless() -> bool:
    """A Linux desktop with zero monitors, where a new Chrome hangs or traps."""
    if not sys.platform.startswith("linux"):
        return False
    done = probe(["xrandr", "--listmonitors"])
    return done is not None and done.returncode == 0 and done.stdout.startswith("Monitors: 0")


def check(private_display: bool) -> None:
    """Report the cause before the page tool launches a Chrome that never opens a window."""
    if not private_display and monitorless():
        raise ValueError(NO_MONITOR)


def unit(runtime: Path) -> str:
    return f"slopmeister-browser-{runtime.name}"


def detail(text: str) -> str:
    """One concrete error line from systemd-run or the display unit, skipping benign noise."""
    lines = [
        line
        for raw in text.splitlines()
        if (line := raw.strip()) and line != "(EE)" and not line.startswith(BENIGN)
    ]
    for prefix in PRIORITY:
        matches = (
            cleaned
            for line in lines
            if line.startswith(prefix)
            and (cleaned := line.removeprefix("(EE) ").strip())
            and cleaned != "Fatal server error:"
        )
        if found := next(matches, ""):
            return found[:CAUSE_LIMIT]
    return lines[0][:CAUSE_LIMIT] if lines else ""


def unit_stopped(runtime: Path) -> bool:
    """Whether the display unit has already exited, so start does not wait out the full timeout."""
    try:
        active = subprocess.run(
            ["systemctl", "--user", "is-active", "--quiet", unit(runtime)],
            capture_output=True,
            env=environment(runtime),
            timeout=PROBE_SECONDS,
        )
    except OSError, subprocess.TimeoutExpired:
        return False
    return active.returncode in STOPPED


def launch(command: list[str], runtime: Path) -> tuple[bool, str]:
    """Start the transient unit and return whether a unit may be live plus any launcher error."""
    try:
        started = subprocess.run(
            command, capture_output=True, text=True, env=environment(runtime), timeout=SECONDS
        )
    except OSError as error:
        return False, detail(str(error)) or "systemd-run failed to run"
    except subprocess.TimeoutExpired:
        return True, "systemd-run timed out"
    if started.returncode:
        cause = detail(f"{started.stderr}\n{started.stdout}")
        return False, cause or f"systemd-run exited with status {started.returncode}"
    return True, ""


def wait_ready(runtime: Path, folder: Path, number: Path) -> tuple[dict[str, str] | None, bool]:
    """Wait until the display writes its number and X socket, stopping early if the unit exits."""
    deadline = time.monotonic() + READY_SECONDS
    while time.monotonic() < deadline:
        value = number.read_text().strip() if number.is_file() else ""
        if value.startswith(":") and (X_SOCKETS / f"X{value[1:]}").exists():
            return {"DISPLAY": value, "XAUTHORITY": str(folder / "xauth")}, False
        time.sleep(0.25)
        if unit_stopped(runtime):
            return None, True
    return None, False


def failure_reason(reason: str, log: Path, exited: bool) -> str:
    if not reason and log.is_file():
        with contextlib.suppress(OSError):
            reason = detail(log.read_text(errors="replace"))
    if reason:
        return reason
    return (
        "the private display exited before reporting a display number"
        if exited
        else "the private display did not start"
    )


def start(runtime: Path) -> dict[str, str]:
    """An X display only this user can reach, as a unit that the last close stops."""
    found = {name: path for name in TOOLS if (path := shutil.which(name))}
    missing = [name for name in TOOLS if name not in found]
    if missing:
        raise ValueError(
            f"BROWSER_PREREQUISITE: the private display is missing {', '.join(missing)}"
        )
    folder = runtime / "display"
    folder.mkdir(mode=0o700)
    number, log = folder / "number", folder / "stderr"
    # xvfb-run -a still invokes the command after exhausting retries, so verify the X socket first.
    keep_alive = (
        f'[ -S "{X_SOCKETS}/X${{DISPLAY#:}}" ] && echo "$DISPLAY" > "$0" && exec sleep infinity'
    )
    command = [
        found["systemd-run"], "--user", "--collect", "--quiet", "--unit=" + unit(runtime),
        f"--property=RuntimeMaxSec={DISPLAY_SECONDS}",
        f"--property=StandardError=file:{log}",
        "/usr/bin/env", "-u", "WAYLAND_DISPLAY", found["xvfb-run"], "-a", "-e", "/dev/stderr",
        "-f", str(folder / "xauth"), "-s", SCREEN,
        "/bin/sh", "-c", keep_alive, str(number),
    ]  # fmt: skip
    launched, reason = launch(command, runtime)
    exited = False
    if launched and not reason:
        ready, exited = wait_ready(runtime, folder, number)
        if ready is not None:
            return ready
    reason = failure_reason(reason, log, exited)
    if launched:
        # Keep display/ if stop is unconfirmed so teardown retains state with this cause.
        with contextlib.suppress(ValueError):
            stop(runtime)
    else:
        shutil.rmtree(folder, ignore_errors=True)
    raise ValueError(f"BROWSER_DISPLAY_FAILED: {reason}")


def stop(runtime: Path) -> None:
    """Stop the profile's display, which ends a Chrome still drawing in it."""
    if not (runtime / "display").exists():
        return
    env = environment(runtime)
    try:
        subprocess.run(
            ["systemctl", "--user", "stop", unit(runtime)],
            capture_output=True,
            env=env,
            timeout=SECONDS,
        )
        active = subprocess.run(
            ["systemctl", "--user", "is-active", "--quiet", unit(runtime)],
            capture_output=True,
            env=env,
            timeout=SECONDS,
        )
    except OSError, subprocess.TimeoutExpired:
        raise ValueError("BROWSER_CLOSE_UNCONFIRMED") from None
    if active.returncode not in STOPPED:
        raise ValueError("BROWSER_CLOSE_UNCONFIRMED")
    shutil.rmtree(runtime / "display")
