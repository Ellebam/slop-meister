"""On a Mac the agent Chrome leaves the operator's app in front."""

from pathlib import Path

import pytest

from slopmeister.session import browser_runtime
from slopmeister.session.playwright import focus, patch

CREATE = (
    'await this._browser._session.send("Target.createTarget", '
    '{ url: "about:blank", browserContextId: this._browserContextId });\n'
)
SELECT = (
    "      async selectTab(index) {\n"
    "        const tab2 = this._tabs[index];\n"
    "        if (!tab2)\n"
    "          throw new Error(`Tab ${index} not found`);\n"
    "        await tab2.page.bringToFront();\n"
    "        await tab2.updateWebMCPTools();\n"
)
# The recorder raises its page on purpose, and that call stays.
RECORDER = "        await context.startRecording();\n        await tab2.page.bringToFront();\n"


@pytest.fixture
def prefix(tmp_path):
    bundle = tmp_path / patch.BUNDLE
    bundle.parent.mkdir(parents=True)
    bundle.write_text(f"head\n{CREATE}{SELECT}{RECORDER}tail\n")
    return tmp_path


def test_mac_install_creates_background_tabs_and_selects_without_raising(prefix):
    patch.patch(prefix, "darwin")
    text = (prefix / patch.BUNDLE).read_text()
    assert "browserContextId: this._browserContextId, background: true }" in text
    select = text[text.index("async selectTab") : text.index("updateWebMCPTools")]
    assert "bringToFront" not in select
    assert RECORDER in text


def test_linux_install_keeps_the_page_tool_unchanged(prefix):
    before = (prefix / patch.BUNDLE).read_bytes()
    patch.patch(prefix, "linux")
    assert (prefix / patch.BUNDLE).read_bytes() == before


@pytest.mark.parametrize("text", [f"{SELECT}{RECORDER}", f"{CREATE}{CREATE}{SELECT}"])
def test_changed_page_tool_fails_the_install_and_writes_nothing(prefix, text):
    (prefix / patch.BUNDLE).write_text(text)
    with pytest.raises(SystemExit, match="BROWSER_PATCH_FAILED"):
        patch.patch(prefix, "darwin")
    assert (prefix / patch.BUNDLE).read_text() == text


FOLDER = Path("/profiles/agent")
OPERATOR_APP = 100
AGENT_CHROME = 200


def macos(monkeypatch, front_pid, command):
    """Fake the macOS helpers with the app now in front and its command line."""
    calls = []

    def helper(arguments):
        calls.append(arguments)
        if arguments[:2] == ["lsappinfo", "front"]:
            return "ASN:0x0-0x1:\n"
        if arguments[:2] == ["lsappinfo", "info"]:
            return f'"pid"={front_pid}\n'
        if arguments[0] == "ps":
            return command
        return "true"

    monkeypatch.setattr(focus, "helper", helper)
    monkeypatch.setattr(focus.sys, "platform", "darwin")
    return calls


def activations(calls):
    return [call[-1] for call in calls if call[0] == "osascript"]


def test_launch_that_took_the_front_gives_it_back_to_the_operator_app(monkeypatch):
    calls = macos(monkeypatch, AGENT_CHROME, f"Google Chrome --user-data-dir={FOLDER} about:blank")
    focus.restore(OPERATOR_APP, FOLDER)
    assert activations(calls) == [str(OPERATOR_APP)]


@pytest.mark.parametrize(
    ("front_pid", "command"),
    [
        (OPERATOR_APP, ""),
        (300, "/Applications/Notes.app/Contents/MacOS/Notes"),
        (400, "Google Chrome --user-data-dir=/Users/operator/Chrome"),
        (500, f"Google Chrome --user-data-dir={FOLDER}-2 about:blank"),
    ],
)
def test_front_the_agent_chrome_did_not_take_stays_where_it_is(monkeypatch, front_pid, command):
    calls = macos(monkeypatch, front_pid, command)
    focus.restore(OPERATOR_APP, FOLDER)
    assert activations(calls) == []


def test_front_is_not_read_outside_a_mac(monkeypatch):
    monkeypatch.setattr(focus.sys, "platform", "linux")
    assert focus.front() is None


def test_launch_that_fails_still_gives_the_front_back(monkeypatch):
    restored = []

    def hang(*_):
        raise ValueError("BROWSER_PAGE_TOOL_FAILED: the page outcome is unknown")

    monkeypatch.setattr(browser_runtime, "keeper_open", lambda _: False)
    monkeypatch.setattr(browser_runtime.display, "stop", lambda _: None)
    monkeypatch.setattr(browser_runtime.display, "check", lambda _: None)
    monkeypatch.setattr(browser_runtime, "keeper", hang)
    monkeypatch.setattr(focus, "front", lambda: OPERATOR_APP)
    monkeypatch.setattr(focus, "restore", lambda before, folder: restored.append((before, folder)))
    with pytest.raises(ValueError, match="BROWSER_PAGE_TOOL_FAILED"):
        browser_runtime.open_keeper(Path("/runtime"), FOLDER, False)
    assert restored == [(OPERATOR_APP, FOLDER)]
