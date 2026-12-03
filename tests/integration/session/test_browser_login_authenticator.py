"""The emulator approval binds to one prompt for the expected account and prints no screen text."""

import json
import subprocess

import pytest

from slopmeister.session import browser_authenticator

ACCOUNT = "agent@example.test"
OTHER = "someone@example.test"
SECRET_CODE = "918273"
NUMBER = "47"

FAKE_ADB = r"""#!/usr/bin/env python3
import json, sys
from pathlib import Path
here = Path(__file__).parent
log = here / "adb.log"
args = sys.argv[3:]
with log.open("a") as handle:
    handle.write(json.dumps(args) + "\n")
    if args[:1] == ["shell"] and args[1].startswith("read "):
        handle.write(json.dumps(["stdin", sys.stdin.read().strip()]) + "\n")
if args[:3] == ["emu", "avd", "name"]:
    print((here / "avd").read_text() + "\nOK")
elif args[:1] == ["exec-out"] and "app_process" in args[1]:
    print(json.loads((here / "screens.json").read_text())["account"])
else:
    screens = json.loads((here / "screens.json").read_text())
    lines = log.read_text().splitlines()
    backs = sum(1 for line in lines if '"keyevent"' in line)
    if args == ["shell", "dumpsys", "window", "InputMethod"]:
        print(screens.get(f"keyboard{backs}", screens["keyboard"]))
    elif args[:3] == ["exec-out", "uiautomator", "dump"]:
        taps = sum(1 for line in lines if '"tap"' in line)
        typed = any('"stdin"' in line for line in lines)
        key = "after" if taps >= 2 else "typed" if typed else "before"
        key = f"back{backs}" if f"back{backs}" in screens else key
        print(screens.get(key, screens["before"]) + "UI hierchary dumped to: /dev/tty")
"""


def node(rid, text="", bounds="[0,0][100,100]", enabled="true", package="com.azure.authenticator"):
    return (
        f'<node text="{text}" resource-id="com.azure.authenticator:id/{rid}" '
        f'package="{package}" enabled="{enabled}" bounds="{bounds}" />'
    )


def screen(*nodes):
    return "<?xml version='1.0' ?><hierarchy rotation=\"0\">" + "".join(nodes) + "</hierarchy>"


def prompt(account=ACCOUNT, typed="", enabled="false"):
    return [
        node("titleTextView", "Are you trying to sign in?"),
        node("auth_message_text_view", f"Example&#10;{account}"),
        node("auth_enter_correct_num_text_input", typed or "Enter number", "[90,530][630,630]"),
        node("positiveButton", "YES", "[530,640][640,720]", enabled),
    ]


def keyboard(shown, area="(0,1516,720,1600)"):
    """The window manager's lines for the keyboard window, as Android 15 prints them."""
    flag = "true" if shown else "false"
    return (
        "  Window #0 Window{727ad08 u0 InputMethod}:\n"
        f"    touchable region=SkRegion({area})\n    isVisible={flag}\n"
    )


ACCOUNT_LIST = screen(
    node("account_list_row_account_username", ACCOUNT),
    node("account_list_row_totp_code", SECRET_CODE),
)


@pytest.fixture(autouse=True)
def tab(tmp_path, monkeypatch):
    """The task tab answers the number read with the page saved by world()."""

    def page(root, command):
        out = "### Result\n" + json.dumps((tmp_path / "page.json").read_text()) + "\n###\n"
        return subprocess.CompletedProcess(command, 0, out, "")

    monkeypatch.setattr(browser_authenticator.runtime, "owned", lambda state: state)
    monkeypatch.setattr(browser_authenticator.runtime, "metadata", lambda root: {"worktree": "/w"})
    monkeypatch.setattr(browser_authenticator.runtime, "workspace", lambda: "/w")
    monkeypatch.setattr(browser_authenticator.runtime, "page", page)


def world(tmp_path, before, typed=None, avd="authenticator", page=None):
    page = page or {"host": "login.microsoftonline.com", "number": NUMBER}
    (tmp_path / "page.json").write_text(json.dumps(page))
    adb = tmp_path / "adb"
    adb.write_text(FAKE_ADB)
    adb.chmod(0o755)
    (tmp_path / "avd").write_text(avd)
    screens = {"before": before, "typed": typed or before, "after": ACCOUNT_LIST}
    screens["keyboard"] = keyboard(False)
    (tmp_path / "screens.json").write_text(json.dumps(screens))
    return adb


def approve(adb, capsys, account=ACCOUNT):
    argv = ["approve", "/state", "--account", account, "--adb", str(adb)]
    code = browser_authenticator.main(argv)
    captured = capsys.readouterr()
    result = subprocess.CompletedProcess([], code, captured.out, captured.err)
    report = json.loads(captured.out) if captured.out.strip() else None
    log = adb.parent / "adb.log"
    actions = [json.loads(line) for line in log.read_text().splitlines()] if log.exists() else []
    return result, report, actions


def assert_quiet(result):
    for secret in (SECRET_CODE, NUMBER, OTHER):
        assert secret not in result.stdout + result.stderr


def test_one_prompt_for_the_account_gets_the_tab_number_and_yes(tmp_path, capsys):
    adb = world(tmp_path, screen(*prompt()), screen(*prompt(typed=NUMBER, enabled="true")))
    result, report, actions = approve(adb, capsys)
    assert result.returncode == 0, result.stderr
    assert report == {"result": "AUTHENTICATOR_APPROVED", "account": ACCOUNT}
    assert ["stdin", NUMBER] in actions
    assert not [a for a in actions if a[0] != "stdin" and NUMBER in " ".join(a)]
    assert ["shell", "input", "tap", "585", "680"] in actions
    assert_quiet(result)


def test_an_account_list_with_codes_is_refused_without_its_text(tmp_path, capsys):
    adb = world(tmp_path, ACCOUNT_LIST)
    result, report, actions = approve(adb, capsys)
    assert result.returncode == 1
    assert report == {"result": "AUTHENTICATOR_NO_PROMPT"}
    assert not [a for a in actions if a[0] in {"shell", "stdin"}]
    assert_quiet(result)


def test_two_prompts_are_refused_before_any_input(tmp_path, capsys):
    adb = world(tmp_path, screen(*prompt(), *prompt(OTHER)))
    result, report, actions = approve(adb, capsys)
    assert result.returncode == 1
    assert report == {"result": "AUTHENTICATOR_NO_PROMPT"}
    assert not [a for a in actions if a[0] in {"shell", "stdin"}]
    assert_quiet(result)


def test_a_prompt_for_another_account_is_refused_before_any_input(tmp_path, capsys):
    adb = world(tmp_path, screen(*prompt(OTHER)))
    result, report, actions = approve(adb, capsys)
    assert result.returncode == 1
    assert report == {"result": "AUTHENTICATOR_WRONG_ACCOUNT"}
    assert not [a for a in actions if a[0] in {"shell", "stdin"}]
    assert_quiet(result)


def test_a_prompt_that_changes_after_typing_is_not_approved(tmp_path, capsys):
    changed = screen(*prompt(OTHER, typed=NUMBER, enabled="true"))
    adb = world(tmp_path, screen(*prompt()), changed)
    result, report, actions = approve(adb, capsys)
    assert result.returncode == 1
    assert report == {"result": "AUTHENTICATOR_WRONG_ACCOUNT"}
    assert ["stdin", NUMBER] in actions
    assert not [a for a in actions if a[0] != "stdin" and NUMBER in " ".join(a)]
    assert ["shell", "input", "tap", "585", "680"] not in actions
    assert_quiet(result)


def test_another_virtual_device_on_the_port_gets_no_input(tmp_path, capsys):
    adb = world(tmp_path, screen(*prompt()), avd="other")
    result, report, actions = approve(adb, capsys)
    assert result.returncode == 1
    assert report == {"result": "AUTHENTICATOR_WRONG_DEVICE"}
    assert not [a for a in actions if a[0] in {"shell", "stdin"}]


def test_a_tab_without_a_microsoft_match_number_gets_no_input(tmp_path, capsys):
    page = {"host": "login.example.test", "number": NUMBER}
    adb = world(tmp_path, screen(*prompt()), page=page)
    result, report, actions = approve(adb, capsys)
    assert result.returncode == 1
    assert report == {"result": "AUTHENTICATOR_NO_MATCH_NUMBER"}
    assert not [a for a in actions if a[0] in {"shell", "stdin"}]


def test_a_number_that_did_not_reach_the_field_is_not_approved(tmp_path, capsys):
    wrong = screen(*prompt(typed="74", enabled="true"))
    adb = world(tmp_path, screen(*prompt()), wrong)
    result, report, actions = approve(adb, capsys)
    assert result.returncode == 1
    assert report == {"result": "AUTHENTICATOR_INPUT_UNCONFIRMED"}
    assert ["shell", "input", "tap", "585", "680"] not in actions
    assert_quiet(result)


def test_a_view_over_the_prompt_from_another_app_gets_no_input(tmp_path, capsys):
    overlay = node("notification", "Example", package="com.android.systemui")
    adb = world(tmp_path, screen(*prompt(), overlay))
    result, report, actions = approve(adb, capsys)
    assert result.returncode == 1
    assert report == {"result": "AUTHENTICATOR_NO_PROMPT"}
    assert not [a for a in actions if a[0] in {"shell", "stdin"}]


def test_the_expected_address_outside_the_account_line_is_refused(tmp_path, capsys):
    swapped = node("auth_message_text_view", f"{ACCOUNT}&#10;{OTHER}")
    rest = [n for n in prompt() if "auth_message_text_view" not in n]
    adb = world(tmp_path, screen(rest[0], swapped, *rest[1:]))
    result, report, actions = approve(adb, capsys)
    assert result.returncode == 1
    assert report == {"result": "AUTHENTICATOR_WRONG_ACCOUNT"}
    assert not [a for a in actions if a[0] in {"shell", "stdin"}]
    assert_quiet(result)


def test_a_browser_state_of_another_workspace_is_not_read(tmp_path, capsys, monkeypatch):
    adb = world(tmp_path, screen(*prompt()))
    monkeypatch.setattr(browser_authenticator.runtime, "workspace", lambda: "/other")
    monkeypatch.setattr(browser_authenticator.runtime, "page", lambda root, command: 1 / 0)
    result, report, actions = approve(adb, capsys)
    assert result.returncode == 1
    assert report == {"result": "AUTHENTICATOR_FOREIGN_STATE"}
    assert actions == []


def keyboard_world(tmp_path, shown_over):
    adb = world(tmp_path, screen(*prompt()), screen(*prompt(typed=NUMBER, enabled="true")))
    screens = json.loads((tmp_path / "screens.json").read_text())
    screens["keyboard"] = shown_over
    (tmp_path / "screens.json").write_text(json.dumps(screens))
    return adb


def test_a_keyboard_over_part_of_yes_gets_no_tap(tmp_path, capsys):
    """The app shows its keyboard with the prompt, so the centre of YES can lie on it."""
    adb = keyboard_world(tmp_path, keyboard(True, "(0,700,720,1600)"))
    result, report, actions = approve(adb, capsys)
    assert report == {"result": "AUTHENTICATOR_APPROVED", "account": ACCOUNT}
    assert [a for a in actions if a[:3] == ["shell", "input", "tap"]][-1][3:] == ["585", "668"]
    assert not [a for a in actions if "keyevent" in a]
    assert_quiet(result)


@pytest.mark.parametrize(
    "shown_over",
    [keyboard(True, "(0,600,720,1600)"), keyboard(True, "(0,700,720,800)(0,0,9,9)"), "", "oops"],
)
def test_a_yes_the_keyboard_may_cover_is_not_pressed(tmp_path, capsys, shown_over):
    adb = keyboard_world(tmp_path, shown_over)
    result, report, actions = approve(adb, capsys)
    assert result.returncode == 1
    assert report == {"result": "AUTHENTICATOR_KEYBOARD_COVERS"}
    assert len([a for a in actions if a[:3] == ["shell", "input", "tap"]]) == 1
    assert not [a for a in actions if "keyevent" in a]
    assert_quiet(result)
