"""The code route reads one named account's code inside one process and gives it only to the tab."""

import json
import shlex
import subprocess

import pytest

from slopmeister.session import browser_authenticator
from tests.integration.session.test_browser_login_authenticator import (
    ACCOUNT,
    OTHER,
    SECRET_CODE,
    assert_quiet,
    keyboard,
    node,
    prompt,
    screen,
    tab,
    world,
)

__all__ = ["tab"]

CODE_PATH = "/common/SAS/ProcessAuth"


def code_page(host="login.microsoftonline.com", field=True):
    return {"host": host, "path": CODE_PATH, "field": field}


def row(account):
    return node("account_list_row_account_username", account, "[40,300][680,380]")


def account_page(account=ACCOUNT, code="918 273", package="com.azure.authenticator", extra=()):
    """The account page as the reader returns it since the app update, with no view ids."""
    texts = ["Approve a sign-in request on your phone.", "17", "One-time password code", code]
    texts += ["Example University", account, *extra]
    views = "".join(
        f'<node text="{text}" resource-id="" package="{package}" bounds="[0,0][9,9]" />'
        for text in texts
    )
    return screen(views)


@pytest.fixture
def filled(monkeypatch):
    """The task tab's fill, which records what reached it and answers like the page helper."""
    calls = []

    def fill(root, args):
        step = json.loads(args.step[0])
        calls.append((step, browser_authenticator.os.environ.get("BROWSER_LOGIN_OTP")))
        return {"result": "BROWSER_LOGIN_SUBMITTED"}

    monkeypatch.setattr(browser_authenticator.browser_login, "fill", fill)
    return calls


def enter(adb, capsys, account=ACCOUNT):
    argv = ["code", "/state", "--account", account, "--adb", str(adb)]
    code = browser_authenticator.main(argv)
    captured = capsys.readouterr()
    result = subprocess.CompletedProcess([], code, captured.out, captured.err)
    log = adb.parent / "adb.log"
    actions = [json.loads(line) for line in log.read_text().splitlines()] if log.exists() else []
    return result, json.loads(captured.out), actions


# The build pushes a stand-in reader, because tests compile nothing.
FAKE_BUILD = 'cat > "$0.source"; "$1" -s emulator-5554 push reader.dex "$2"'


@pytest.fixture(autouse=True)
def build(monkeypatch, tmp_path):
    script = FAKE_BUILD.replace('"$0.source"', f'"{tmp_path}/source"').replace(
        '"$2"', browser_authenticator.reader.DEX
    )
    monkeypatch.setattr(browser_authenticator.reader, "BUILD", script)
    return tmp_path / "source"


def code_world(tmp_path, accounts, page=None, opened=None, avd="authenticator"):
    adb = world(tmp_path, screen(*map(row, accounts)), avd=avd, page=page or code_page())
    screens = json.loads((tmp_path / "screens.json").read_text())
    screens["account"] = opened or account_page()
    (tmp_path / "screens.json").write_text(json.dumps(screens))
    return adb


def taps(actions):
    return [a for a in actions if a[:3] == ["shell", "input", "tap"]]


@pytest.mark.parametrize(("shown", "given"), [("918 273", SECRET_CODE), ("9182 7364", "91827364")])
def test_the_one_named_account_gives_its_code_to_the_tab_only(
    tmp_path, capsys, filled, shown, given
):
    adb = code_world(tmp_path, [OTHER, ACCOUNT.upper()], opened=account_page(code=shown))
    result, report, actions = enter(adb, capsys)
    assert result.returncode == 0, result.stderr
    assert report == {"result": "AUTHENTICATOR_CODE_ENTERED", "account": ACCOUNT}
    step = {
        "url": "https://login.microsoftonline.com" + CODE_PATH,
        "fields": [["#idTxtBx_SAOTCC_OTC", "BROWSER_LOGIN_OTP"]],
        "submit": "#idSubmit_SAOTCC_Continue",
    }
    assert filled == [(step, given)]
    assert "BROWSER_LOGIN_OTP" not in browser_authenticator.os.environ
    assert taps(actions) == [["shell", "input", "tap", "360", "340"]]
    assert ["shell", "input", "keyevent", "4"] in actions
    assert not [a for a in actions if given in " ".join(a)]
    assert given not in result.stdout + result.stderr
    assert_quiet(result)
    reader = browser_authenticator.reader
    assert ["push", "reader.dex", reader.DEX] in actions
    assert ["exec-out", reader.RUN] in actions
    removal = actions.index(["shell", "rm", "-f", reader.DEX])
    assert removal > actions.index(["exec-out", reader.RUN])


def test_a_reader_that_android_breaks_stops_and_is_removed(tmp_path, capsys, filled):
    adb = code_world(tmp_path, [ACCOUNT], opened="Exception in thread main")
    result, report, actions = enter(adb, capsys)
    assert result.returncode == 1
    assert report == {"result": "AUTHENTICATOR_READER_FAILED"}
    assert ["shell", "rm", "-f", browser_authenticator.reader.DEX] in actions
    # The app's screen is unknown, so no BACK can reach a prompt that came meanwhile.
    assert ["shell", "input", "keyevent", "4"] not in actions
    assert filled == []


def test_a_failed_build_reads_nothing(tmp_path, capsys, filled, monkeypatch):
    monkeypatch.setattr(browser_authenticator.reader, "BUILD", "exit 3")
    adb = code_world(tmp_path, [ACCOUNT])
    result, report, actions = enter(adb, capsys)
    assert report == {"result": "AUTHENTICATOR_READER_FAILED"}
    assert not [a for a in actions if a[:1] == ["exec-out"] and "app_process" in a[1]]
    assert filled == []


@pytest.mark.parametrize(
    "page",
    [code_page(host="login.example.test"), code_page(field=False), {"host": "x"}],
)
def test_a_tab_without_the_microsoft_code_page_gets_nothing(tmp_path, capsys, filled, page):
    adb = code_world(tmp_path, [ACCOUNT], page=page)
    result, report, actions = enter(adb, capsys)
    assert result.returncode == 1
    assert report == {"result": "AUTHENTICATOR_NO_CODE_PAGE"}
    assert actions == [] and filled == []


def test_another_virtual_device_is_not_read(tmp_path, capsys, filled):
    adb = code_world(tmp_path, [ACCOUNT], avd="other")
    result, report, actions = enter(adb, capsys)
    assert report == {"result": "AUTHENTICATOR_WRONG_DEVICE"}
    assert not taps(actions) and filled == []


@pytest.mark.parametrize(
    ("accounts", "refusal"),
    [([ACCOUNT, ACCOUNT], "AUTHENTICATOR_SEVERAL_ACCOUNTS"), ([OTHER], "AUTHENTICATOR_NO_ACCOUNT")],
)
def test_no_single_named_account_is_not_opened(tmp_path, capsys, filled, accounts, refusal):
    adb = code_world(tmp_path, accounts)
    result, report, actions = enter(adb, capsys)
    assert result.returncode == 1
    assert report == {"result": refusal}
    assert not taps(actions) and filled == []
    assert_quiet(result)


def test_a_locked_app_is_not_passed(tmp_path, capsys, filled):
    adb = code_world(tmp_path, [ACCOUNT])
    lock = screen(node("lockPattern", package="com.android.systemui"))
    screens = json.loads((tmp_path / "screens.json").read_text())
    screens["before"] = lock
    (tmp_path / "screens.json").write_text(json.dumps(screens))
    result, report, actions = enter(adb, capsys)
    assert report == {"result": "AUTHENTICATOR_LOCKED"}
    assert not taps(actions) and filled == []


@pytest.mark.parametrize(
    ("opened", "refusal"),
    [
        (account_page(OTHER), "AUTHENTICATOR_WRONG_ACCOUNT"),
        (account_page(extra=[OTHER]), "AUTHENTICATOR_WRONG_ACCOUNT"),
        (account_page(extra=["9182 7364"]), "AUTHENTICATOR_NO_CODE"),
        (account_page(code="91827"), "AUTHENTICATOR_NO_CODE"),
        (account_page(code=""), "AUTHENTICATOR_NO_CODE"),
        (account_page(package="com.android.systemui"), "AUTHENTICATOR_LOCKED"),
        (
            screen(row(ACCOUNT), node("account_list_row_totp_code", "918 273")),
            "AUTHENTICATOR_NO_CODE",
        ),
    ],
)
def test_an_account_page_that_does_not_bind_gives_no_code(
    tmp_path, capsys, filled, opened, refusal
):
    adb = code_world(tmp_path, [ACCOUNT], opened=opened)
    result, report, actions = enter(adb, capsys)
    assert result.returncode == 1
    assert report == {"result": refusal}
    assert filled == []
    assert ["shell", "input", "keyevent", "4"] in actions
    assert_quiet(result)


def test_the_reader_builds_on_the_emulator_host(monkeypatch):
    """Through ssh, the remote shell must see the same build command a local run uses."""
    seen = []

    def run(command, **options):
        seen.append((command, options.get("input")))
        return subprocess.CompletedProcess(command, 0, "", "")

    monkeypatch.setattr(browser_authenticator.subprocess, "run", run)
    device = browser_authenticator.Device("~/Android/Sdk/platform-tools/adb", "linux")
    with pytest.raises(browser_authenticator.Refused, match="AUTHENTICATOR_READER_FAILED"):
        device.unsettled_screen()
    (build, source), reading, removal = seen
    reader = browser_authenticator.reader
    assert build[:3] == ["ssh", "linux", "--"]
    assert shlex.split(" ".join(build[3:-1])) == ["sh", "-c", reader.BUILD, "sh"]
    assert build[-1] == "~/Android/Sdk/platform-tools/adb"
    assert source == reader.SOURCE
    assert reading[0][-1] == shlex.quote(reader.RUN)
    assert removal[0][-3:] == ["shell", "rm", "-f", reader.DEX][-3:]


def test_a_list_that_scrolls_is_not_opened(tmp_path, capsys, filled):
    """A second account of that name could sit below the visible rows."""
    adb = code_world(tmp_path, [ACCOUNT])
    screens = json.loads((tmp_path / "screens.json").read_text())
    scroller = '<node resource-id="" package="com.azure.authenticator" scrollable="true" />'
    key = next(k for k, v in screens.items() if "account_list_row" in v)
    screens[key] = screens[key].replace("</hierarchy>", scroller + "</hierarchy>")
    (tmp_path / "screens.json").write_text(json.dumps(screens))
    result, report, actions = enter(adb, capsys)
    assert report == {"result": "AUTHENTICATOR_LIST_SCROLLS"}
    assert not taps(actions) and filled == []


def test_a_reader_that_cannot_be_removed_gives_no_code(monkeypatch):
    attempts = []

    def run(command, **options):
        if "rm" in command:
            attempts.append(command)
            return subprocess.CompletedProcess(command, 1, "", "")
        out = account_page() if "app_process" in " ".join(command) else ""
        return subprocess.CompletedProcess(command, 0, out, "")

    monkeypatch.setattr(browser_authenticator.subprocess, "run", run)
    device = browser_authenticator.Device("adb", None)
    with pytest.raises(browser_authenticator.Refused, match="AUTHENTICATOR_READER_LEFT"):
        device.unsettled_screen()
    assert len(attempts) == 2


def keys(actions):
    return [a for a in actions if a[:3] == ["shell", "input", "keyevent"]]


def leftover(tmp_path, accounts, behind, shown=1):
    """A prompt over the account list, which the app opens with its keyboard shown."""
    adb = code_world(tmp_path, accounts)
    screens = json.loads((tmp_path / "screens.json").read_text())
    rows = screens["before"]
    screens["before"] = screen(*prompt())
    for backs in range(shown):
        screens[f"keyboard{backs}"] = keyboard(True, "(0,1012,720,1600)")
    for count, shows in enumerate(behind, start=1):
        screens[f"back{count}"] = rows if shows == "list" else screen(*prompt(shows))
    (tmp_path / "screens.json").write_text(json.dumps(screens))
    return adb


def test_a_leftover_prompt_for_the_account_is_closed_before_its_code_is_read(
    tmp_path, capsys, filled
):
    """An earlier request's prompt stays open over the list and hides the account rows."""
    adb = leftover(tmp_path, [ACCOUNT], [ACCOUNT, "list"])
    result, report, actions = enter(adb, capsys)
    assert report == {"result": "AUTHENTICATOR_CODE_ENTERED", "account": ACCOUNT}
    first_tap = actions.index(taps(actions)[0])
    assert len([a for a in actions[:first_tap] if a in keys(actions)]) == 2
    assert taps(actions) == [["shell", "input", "tap", "360", "340"]]
    assert len(filled) == 1
    assert_quiet(result)
    # Each BACK follows a keyboard read and then the screen it checked, never a stale screen.
    for back in [i for i, a in enumerate(actions[:first_tap]) if a in keys(actions)]:
        reads = [a[:3] for a in actions[:back] if a[:3] != ["shell", "input", "keyevent"]]
        assert reads[-2:] == [["shell", "dumpsys", "window"], ["exec-out", "uiautomator", "dump"]]


@pytest.mark.parametrize(
    ("setup", "outcome"),
    [
        ((OTHER, [], 1), ("AUTHENTICATOR_WRONG_ACCOUNT", 0)),
        ((ACCOUNT, [OTHER], 1), ("AUTHENTICATOR_WRONG_ACCOUNT", 1)),
        ((ACCOUNT, [ACCOUNT], 0), ("AUTHENTICATOR_PROMPT_LEFT", 1)),
        ((ACCOUNT, [ACCOUNT, ACCOUNT], 1), ("AUTHENTICATOR_PROMPT_LEFT", 2)),
        ((ACCOUNT, [ACCOUNT], 2), ("AUTHENTICATOR_PROMPT_LEFT", 1)),
    ],
)
def test_a_prompt_that_does_not_clear_for_the_account_opens_no_row(
    tmp_path, capsys, filled, setup, outcome
):
    (first, behind, shown), (refusal, pressed) = setup, outcome
    adb = leftover(tmp_path, [ACCOUNT], behind, shown)
    screens = json.loads((tmp_path / "screens.json").read_text())
    screens["before"] = screen(*prompt(first))
    (tmp_path / "screens.json").write_text(json.dumps(screens))
    result, report, actions = enter(adb, capsys)
    assert result.returncode == 1
    assert report == {"result": refusal}
    assert len(keys(actions)) == pressed
    assert not taps(actions) and filled == []
    assert_quiet(result)


def test_a_prompt_that_comes_while_the_code_is_read_is_left_alone(tmp_path, capsys, filled):
    """BACK would close another sign-in's prompt, which this route never checked."""
    adb = code_world(tmp_path, [ACCOUNT], opened=screen(*prompt(OTHER)))
    result, report, actions = enter(adb, capsys)
    assert report == {"result": "AUTHENTICATOR_NO_CODE"}
    assert not keys(actions) and filled == []
    assert_quiet(result)
