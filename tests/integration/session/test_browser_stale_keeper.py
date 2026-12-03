"""A keeper and Chrome that outlive the page tool's record are replaced, and nothing else is."""

import subprocess
import sys
from types import SimpleNamespace

import pytest

from slopmeister.session import browser_display as display
from slopmeister.session import browser_lock as lock
from slopmeister.session import browser_runtime as runtime

# A process that names its arguments only after its start ends, because macOS cannot read them
# while the Python launcher still replaces itself.
IDLE = "import time; print(flush=True); time.sleep(120)"

# Runs as the page tool's daemon script. It starts a Chrome stand-in that names itself in the
# profile lock, as Chrome does, and closes it on a stop signal, as the keeper does.
KEEPER = (
    f"IDLE = {IDLE!r}\n"
    + """
import os, signal, subprocess, sys
folder = sys.argv[-1].split("=", 1)[1]
chrome = subprocess.Popen(
    [sys.executable, "-c", IDLE, "--user-data-dir=" + folder], stdout=subprocess.PIPE
)
chrome.stdout.readline()
lock = os.path.join(folder, "SingletonLock")
os.symlink(f"host-{chrome.pid}", lock)
def stop(*_):
    chrome.terminate()
    chrome.wait()
    os.unlink(lock)
    sys.exit(0)
signal.signal(signal.SIGTERM, stop)
print(chrome.pid, flush=True)
signal.pause()
"""
)


@pytest.fixture
def daemon(tmp_path, monkeypatch):
    script = tmp_path / "cliDaemon.js"
    script.write_text(KEEPER)
    monkeypatch.setattr(runtime, "DAEMON", script)
    return script


@pytest.fixture
def launched(monkeypatch):
    """Record when the page tool is asked to open a keeper, with no Node, display or focus."""
    page_tool = SimpleNamespace(calls=[], listing=(0, "(no browsers)\n"), on_open=lambda: None)

    def tool(_work, _runtime, arguments, _extra=None):
        page_tool.calls.append(arguments)
        if arguments[1:2] == ["open"]:
            page_tool.at_open = page_tool.on_open()
        code, output = page_tool.listing if arguments == ["list"] else (0, "")
        return subprocess.CompletedProcess(arguments, code, output, "")

    monkeypatch.setattr(runtime, "tool", tool)
    monkeypatch.setattr(display, "check", lambda _private: None)
    monkeypatch.setattr(runtime.focus, "front", lambda: None)
    return page_tool


@pytest.fixture
def spawn():
    started = []

    def start(*arguments):
        child = subprocess.Popen([sys.executable, *arguments], stdout=subprocess.PIPE, text=True)
        started.append(child)
        return child

    yield start
    # A stop signal, so a keeper stand-in also stops its Chrome stand-in.
    for child in started:
        child.terminate()
        child.wait(timeout=5)


@pytest.fixture
def folder(tmp_path):
    profile = tmp_path / "example-client"
    profile.mkdir()
    return profile


def stale_keeper(spawn, folder, daemon):
    """A keeper whose session record the temp cleaner removed, still running with its Chrome."""
    keeper = spawn(str(daemon), "keep", f"--profile={folder}")
    chrome = int(keeper.stdout.readline())
    assert lock.holders(folder, daemon) == [
        (keeper.pid, lock.running(keeper.pid)[1]),
        (chrome, lock.running(chrome)[1]),
    ]
    return keeper, chrome


def test_a_keeper_missing_from_the_list_is_stopped_before_a_new_chrome_opens(
    launched, spawn, folder, daemon, tmp_path
):
    keeper, chrome = stale_keeper(spawn, folder, daemon)
    neighbour = spawn("-c", IDLE, f"--user-data-dir={folder}-other")
    launched.on_open = lambda: (keeper.poll(), lock.running(chrome))
    runtime.open_keeper(tmp_path, folder, private_display=False)
    assert launched.calls[0] == ["list"] and launched.at_open == (0, None)
    assert not (folder / lock.PROFILE_LOCK).is_symlink()
    assert neighbour.poll() is None


def test_a_failed_list_leaves_the_running_keeper_alone(launched, spawn, folder, daemon, tmp_path):
    launched.listing = (1, "")
    keeper, chrome = stale_keeper(spawn, folder, daemon)
    runtime.open_keeper(tmp_path, folder, private_display=False)
    assert keeper.poll() is None and lock.running(chrome) is not None


@pytest.mark.parametrize("flag", ["--user-data-dir={}-other", "--user-data-dir={}"])
def test_a_lock_naming_a_process_without_a_keeper_of_this_profile_signals_nothing(
    launched, spawn, folder, daemon, flag
):
    # The second process carries the exact profile, but its parent is no keeper.
    other = spawn("-c", IDLE, flag.format(folder))
    other.stdout.readline()
    (folder / lock.PROFILE_LOCK).symlink_to(f"host-{other.pid}")
    assert lock.holders(folder, daemon) == []
    runtime.open_keeper(folder.parent, folder, private_display=False)
    assert launched.calls[1][1] == "open" and other.poll() is None
