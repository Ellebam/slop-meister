"""Approve a Microsoft number match or enter an account's code from the Authenticator emulator.

The number comes from the task tab and the app is read through the accessibility dump, because
the app marks its window secure. Only the result and the expected account leave this process, so
account lists, one-time codes and the match number never reach the session.
"""

import argparse
import json
import os
import re
import shlex
import subprocess
import time
import xml.etree.ElementTree as ET

from slopmeister.session import authenticator_nodes as reader
from slopmeister.session import browser_login
from slopmeister.session import browser_runtime as runtime

SERIAL = "emulator-5554"
AVD = "authenticator"
PACKAGE = "com.azure.authenticator"
MICROSOFT_HOST = "login.microsoftonline.com"
COMMAND_SECONDS = 30
GONE_SECONDS = 10
POLL_SECONDS = 1
# The number element is read only on the Microsoft sign-in origin, never on another page.
NUMBER_JS = (
    "() => JSON.stringify({host: location.host, number: location.origin === "
    f'"https://{MICROSOFT_HOST}" && '
    'document.querySelector("#idRichContext_DisplaySign")?.innerText?.trim() || ""})'
)
# Microsoft's verification code page, read only on the sign-in origin.
CODE_FIELD, CODE_SUBMIT = "#idTxtBx_SAOTCC_OTC", "#idSubmit_SAOTCC_Continue"
CODE_PAGE_JS = (
    "() => JSON.stringify({host: location.host, path: location.pathname, field: location.origin "
    f'=== "https://{MICROSOFT_HOST}" && !!document.querySelector("{CODE_FIELD}")}})'
)
# The number reaches the device on standard input, so no host process argument carries it.
TYPE_FROM_INPUT = 'read -r n; input text "$n"'
TITLE, MESSAGE, FIELD, YES = (
    "titleTextView",
    "auth_message_text_view",
    "auth_enter_correct_num_text_input",
    "positiveButton",
)
SAFE_PATH = re.compile(r"[~A-Za-z0-9/._-]+")
SAFE_HOST = re.compile(r"[A-Za-z0-9][A-Za-z0-9._-]*")


ROW_NAME = "account_list_row_account_username"
BACK = ("shell", "input", "keyevent", "4")
# The dump holds only the app's window, so the keyboard over it is read from the window manager.
KEYBOARD = ("shell", "dumpsys", "window", "InputMethod")
KEYBOARD_SHOWN = re.compile(r"isVisible=(true|false)")
KEYBOARD_AREA = re.compile(r"touchable region=SkRegion\(\((-?\d+),(-?\d+),(-?\d+),(-?\d+)\)\)")
# The tap stays this far from the keyboard's edge.
TAP_MARGIN = 4
CODE_PATTERN = re.compile(r"[0-9]{6}|[0-9]{8}")


class Refused(Exception):
    """A check failed. The message is a fixed result code that carries no screen text."""


def emit(result: str, account: str | None = None) -> None:
    report = {"result": result}
    if account:
        report["account"] = account
    print(json.dumps(report))


def tab_read(state: str, script: str, refusal: str) -> tuple[object, dict]:
    """The state's root and the task tab's answer to one narrow page read."""
    try:
        root = runtime.owned(state)
        mine = runtime.metadata(root)["worktree"] == str(runtime.workspace())
        out = runtime.page(root, ["eval", script]).stdout if mine else ""
    except OSError, ValueError:
        raise Refused(refusal) from None
    if not mine:
        raise Refused("AUTHENTICATOR_FOREIGN_STATE")
    match = re.search(r"### Result\n(.*?)\n###", out, re.S)
    try:
        page = json.loads(json.loads(match.group(1))) if match else {}
    except TypeError, ValueError:
        page = {}
    return root, page if isinstance(page, dict) else {}


def tab_number(state: str) -> str:
    _, page = tab_read(state, NUMBER_JS, "AUTHENTICATOR_NO_MATCH_NUMBER")
    number = str(page.get("number", ""))
    if page.get("host") != MICROSOFT_HOST or not re.fullmatch(r"[0-9]{2,3}", number):
        raise Refused("AUTHENTICATOR_NO_MATCH_NUMBER")
    return number


class Device:
    def __init__(self, adb: str, host: str | None):
        if host and not (SAFE_HOST.fullmatch(host) and SAFE_PATH.fullmatch(adb)):
            raise SystemExit("--host must be an ssh alias and --adb a plain path")
        self.host = ["ssh", host, "--"] if host else []
        self.prefix = [*self.host, adb, "-s", SERIAL]
        self.adb = adb
        self.remote = bool(host)

    def run(self, *args: str, given: str | None = None) -> str:
        quoted = [shlex.quote(a) for a in args] if self.remote else list(args)
        result = subprocess.run(
            self.prefix + quoted,
            input=given,
            capture_output=True,
            text=True,
            timeout=COMMAND_SECONDS,
        )
        if result.returncode:
            raise Refused("AUTHENTICATOR_DEVICE_ERROR")
        return result.stdout

    def require_target(self) -> None:
        if self.run("emu", "avd", "name").splitlines()[:1] != [AVD]:
            raise Refused("AUTHENTICATOR_WRONG_DEVICE")

    def screen(self) -> list[ET.Element]:
        data = self.run("exec-out", "uiautomator", "dump", "/dev/tty")
        return parse(data, "AUTHENTICATOR_NO_SCREEN")

    def unsettled_screen(self) -> list[ET.Element]:
        """The screen through the node reader, built on the emulator host and deleted after use."""
        command = ["sh", "-c", reader.BUILD, "sh"]
        # The adb path stays unquoted like the prefix, so the host's shell expands its tilde.
        command = [shlex.quote(a) for a in command] if self.remote else command
        try:
            built = subprocess.run(
                [*self.host, *command, self.adb],
                input=reader.SOURCE,
                capture_output=True,
                text=True,
                timeout=COMMAND_SECONDS,
            )
            if built.returncode:
                raise Refused("AUTHENTICATOR_READER_FAILED")
            return parse(self.run("exec-out", reader.RUN), "AUTHENTICATOR_READER_FAILED")
        except Refused as refusal:
            # An Android update can break the reader's hidden classes, which is no device fault.
            if str(refusal) == "AUTHENTICATOR_DEVICE_ERROR":
                raise Refused("AUTHENTICATOR_READER_FAILED") from None
            raise
        finally:
            self.remove_reader()

    def remove_reader(self) -> None:
        for _ in range(2):
            try:
                self.run("shell", "rm", "-f", reader.DEX)
                return
            except Refused:
                pass
        raise Refused("AUTHENTICATOR_READER_LEFT")

    def tap(self, node: ET.Element) -> None:
        left, top, right, bottom = bounds(node)
        self.tap_at((left + right) // 2, (top + bottom) // 2)

    def tap_at(self, x: int, y: int) -> None:
        self.run("shell", "input", "tap", str(x), str(y))

    def keyboard(self) -> tuple[int, ...] | None:
        """The shown keyboard's touch area, which takes every tap inside it, or None."""
        out = self.run(*KEYBOARD)
        shown, areas = KEYBOARD_SHOWN.findall(out), KEYBOARD_AREA.findall(out)
        if shown == ["false"]:
            return None
        if shown != ["true"] or len(areas) != 1:
            raise Refused("AUTHENTICATOR_KEYBOARD_COVERS")
        return tuple(map(int, areas[0]))


def bounds(node: ET.Element) -> tuple[int, ...]:
    return tuple(map(int, re.findall(r"-?\d+", node.get("bounds", ""))[:4]))


def parse(data: str, refusal: str) -> list[ET.Element]:
    start, end = data.find("<?xml"), data.rfind("</hierarchy>")
    if start < 0 or end < 0:
        raise Refused(refusal)
    try:
        root = ET.fromstring(data[start : end + len("</hierarchy>")])
    except ET.ParseError:
        raise Refused(refusal) from None
    return list(root.iter("node"))


def by_id(nodes: list[ET.Element], rid: str) -> list[ET.Element]:
    return [n for n in nodes if n.get("resource-id", "").split("/")[-1] == rid]


def prompt(nodes: list[ET.Element], account: str) -> dict[str, ET.Element]:
    """The one approval prompt's controls, refused unless it names exactly the expected account."""
    if {n.get("package") for n in nodes} != {PACKAGE}:
        raise Refused("AUTHENTICATOR_NO_PROMPT")
    found = {rid: by_id(nodes, rid) for rid in (TITLE, MESSAGE, FIELD, YES)}
    if any(len(items) != 1 for items in found.values()):
        raise Refused("AUTHENTICATOR_NO_PROMPT")
    require_account(found[MESSAGE][0], account)
    return {rid: items[0] for rid, items in found.items()}


def require_account(message: ET.Element, account: str) -> None:
    # The message is the organization line, then the account line.
    lines = message.get("text", "").casefold().splitlines()
    if not lines or lines[-1].strip() != account.casefold():
        raise Refused("AUTHENTICATOR_WRONG_ACCOUNT")


def uncovered(node: ET.Element, keyboard: tuple[int, ...] | None) -> tuple[int, int]:
    """A point on the node outside the keyboard, because the keyboard takes a tap meant for YES."""
    left, top, right, bottom = bounds(node)
    if keyboard:
        bottom = min(bottom, keyboard[1] - TAP_MARGIN)
    if bottom - top < 2 * TAP_MARGIN:
        raise Refused("AUTHENTICATOR_KEYBOARD_COVERS")
    return (left + right) // 2, (top + bottom) // 2


def approve(device: Device, state: str, account: str) -> str:
    number = tab_number(state)
    device.require_target()
    controls = prompt(device.screen(), account)
    device.tap(controls[FIELD])
    device.run("shell", TYPE_FROM_INPUT, given=number + "\n")
    controls = prompt(device.screen(), account)
    if controls[FIELD].get("text") != number or controls[YES].get("enabled") != "true":
        raise Refused("AUTHENTICATOR_INPUT_UNCONFIRMED")
    device.tap_at(*uncovered(controls[YES], device.keyboard()))
    deadline = time.monotonic() + GONE_SECONDS
    while time.monotonic() < deadline:
        nodes = device.screen()
        if not by_id(nodes, TITLE):
            if {n.get("package") for n in nodes} != {PACKAGE}:
                return "AUTHENTICATOR_LOCKED"
            return "AUTHENTICATOR_APPROVED"
        time.sleep(POLL_SECONDS)
    return "AUTHENTICATOR_UNCONFIRMED"


def code_page(state: str) -> tuple[object, str]:
    """The state's root and the address of the task tab's Microsoft code page."""
    root, page = tab_read(state, CODE_PAGE_JS, "AUTHENTICATOR_NO_CODE_PAGE")
    path = page.get("path")
    if page.get("host") != MICROSOFT_HOST or page.get("field") is not True:
        raise Refused("AUTHENTICATOR_NO_CODE_PAGE")
    if not isinstance(path, str) or not path.startswith("/"):
        raise Refused("AUTHENTICATOR_NO_CODE_PAGE")
    return root, f"https://{MICROSOFT_HOST}{path}"


def app_only(nodes: list[ET.Element], refusal: str) -> None:
    packages = {n.get("package") for n in nodes}
    if PACKAGE not in packages:
        raise Refused("AUTHENTICATOR_LOCKED")
    if packages != {PACKAGE}:
        raise Refused(refusal)


def named(node: ET.Element, account: str) -> bool:
    return node.get("text", "").strip().casefold() == account


def leftover(nodes: list[ET.Element], account: str) -> bool:
    """Whether the screen is one approval prompt for the account, refusing any other prompt."""
    if not by_id(nodes, TITLE):
        return False
    app_only(nodes, "AUTHENTICATOR_NO_ACCOUNT_LIST")
    messages = by_id(nodes, MESSAGE)
    if len(by_id(nodes, TITLE)) != 1 or len(messages) != 1:
        raise Refused("AUTHENTICATOR_NO_ACCOUNT_LIST")
    require_account(messages[0], account)
    return True


def clear_prompt(device: Device, account: str) -> list[ET.Element]:
    """Close a leftover approval prompt for the account unanswered, and return the screen behind."""
    nodes = device.screen()
    for pressed in range(2):
        if not by_id(nodes, TITLE):
            return nodes
        # The keyboard is read first, so BACK goes to the prompt that was checked last.
        keyboard = device.keyboard()
        nodes = device.screen()
        if not leftover(nodes, account):
            return nodes
        # With the keyboard shown, BACK only hides it, so the closing BACK needs it hidden.
        if pressed and keyboard:
            raise Refused("AUTHENTICATOR_PROMPT_LEFT")
        device.run(*BACK)
        nodes = device.screen()
        if not keyboard:
            break
    if by_id(nodes, TITLE):
        raise Refused("AUTHENTICATOR_PROMPT_LEFT")
    return nodes


def account_code(device: Device, account: str) -> str:
    """Open the one account row that names the account and read its code."""
    nodes = clear_prompt(device, account)
    app_only(nodes, "AUTHENTICATOR_NO_ACCOUNT_LIST")
    if not by_id(nodes, ROW_NAME):
        raise Refused("AUTHENTICATOR_NO_ACCOUNT_LIST")
    # The dump holds only visible rows, so a list that scrolls can hide a second match.
    if any(n.get("scrollable") == "true" for n in nodes):
        raise Refused("AUTHENTICATOR_LIST_SCROLLS")
    rows = [n for n in by_id(nodes, ROW_NAME) if named(n, account)]
    if len(rows) != 1:
        raise Refused("AUTHENTICATOR_NO_ACCOUNT" if not rows else "AUTHENTICATOR_SEVERAL_ACCOUNTS")
    device.tap(rows[0])
    nodes = []
    try:
        nodes = device.unsettled_screen()
        return page_code(nodes, account)
    finally:
        # An unread screen or a prompt that came meanwhile can belong to a sign-in this route
        # did not check, so BACK goes only to a page it read.
        if nodes and not by_id(nodes, TITLE):
            device.run(*BACK)


def page_code(nodes: list[ET.Element], account: str) -> str:
    """The code of an account page that names exactly the account."""
    app_only(nodes, "AUTHENTICATOR_NO_CODE")
    # The list and a prompt also show an address, but only the opened page binds its code.
    if by_id(nodes, ROW_NAME) or by_id(nodes, TITLE):
        raise Refused("AUTHENTICATOR_NO_CODE")
    # Since the app update of 2026-11-25 the account page names none of its views, so the page
    # is bound by its one address and its one code, shown in groups split by a space.
    names = [n for n in nodes if "@" in n.get("text", "")]
    if len(names) != 1 or not named(names[0], account):
        raise Refused("AUTHENTICATOR_WRONG_ACCOUNT")
    texts = [n.get("text", "").replace(" ", "") for n in nodes]
    codes = [t for t in texts if CODE_PATTERN.fullmatch(t)]
    if len(codes) != 1:
        raise Refused("AUTHENTICATOR_NO_CODE")
    return codes[0]


def enter_code(device: Device, state: str, account: str) -> str:
    root, address = code_page(state)
    device.require_target()
    code = account_code(device, account.casefold())
    # The code reaches the page helper only inside this process, as a generated code would.
    os.environ["BROWSER_LOGIN_OTP"] = code
    step = {"url": address, "fields": [[CODE_FIELD, "BROWSER_LOGIN_OTP"]], "submit": CODE_SUBMIT}
    try:
        filled = browser_login.fill(root, argparse.Namespace(step=[json.dumps(step)]))
    except OSError, ValueError:
        return "AUTHENTICATOR_CODE_UNCONFIRMED"
    finally:
        del os.environ["BROWSER_LOGIN_OTP"]
    if filled.get("result") == "BROWSER_LOGIN_SUBMITTED":
        return "AUTHENTICATOR_CODE_ENTERED"
    if filled.get("phase") == "preflight":
        return "AUTHENTICATOR_CODE_NOT_ENTERED"
    return "AUTHENTICATOR_CODE_UNCONFIRMED"


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = parser.add_subparsers(dest="command", required=True)
    commands = {
        "approve": (approve, "enter the task tab's match number and press YES"),
        "code": (enter_code, "enter the account's current code in the task tab's code page"),
    }
    for name, (_, text) in commands.items():
        act = sub.add_parser(name, help=text)
        act.add_argument("state", help="the browser-login state of the task tab")
        act.add_argument("--account", required=True, help="the sign-in account the app must name")
        act.add_argument("--host", help="ssh alias of the host that runs the emulator")
        act.add_argument("--adb", default="adb", help="adb path on that host")
    args = parser.parse_args(argv)
    act, _ = commands[args.command]
    try:
        result = act(Device(args.adb, args.host), args.state, args.account)
    except Refused as refusal:
        emit(str(refusal))
        return 1
    except subprocess.TimeoutExpired:
        emit("AUTHENTICATOR_TIMEOUT")
        return 1
    except OSError:
        emit("AUTHENTICATOR_DEVICE_ERROR")
        return 1
    emit(result, args.account)
    return 0 if result in {"AUTHENTICATOR_APPROVED", "AUTHENTICATOR_CODE_ENTERED"} else 1
