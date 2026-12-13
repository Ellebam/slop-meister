"""Run page commands in a session's own tab of a named, persistent Chrome profile."""

from pathlib import Path
import re
import shutil
import subprocess
import tempfile

from slopmeister.session import browser_display as display
from slopmeister.session import browser_lock as lock
from slopmeister.session import browser_state as state
from slopmeister.session.browser_state import (
    OPEN_TABS,
    PREFIX,
    SECONDS,
    TEMP_ROOT,
    data_home,
    environment,
    failure,
    hide,
    https_url,
    metadata,
    node,
    private_directory,
    remove,
    runtime_of,
    save,
    workspace,
)
from slopmeister.session.browser_state import configuration as _configuration
from slopmeister.session.browser_state import owned as owned
from slopmeister.session.browser_state import request as protocol_request
from slopmeister.session.browser_state import socket as socket
from slopmeister.session.playwright import focus

DATA_HOME = data_home()
PAGE_ENTRY = DATA_HOME / state.PAGE_CLI
LIBRARY = DATA_HOME / "playwright/node_modules/playwright-core"
# The page tool's daemon script, which runs the keeper and starts its Chrome.
DAEMON = LIBRARY / "lib/entry/cliDaemon.js"
SESSION = "job"
# The page tool session that holds the profile's Chrome while any state uses it.
KEEPER = "keep"
VIEWPORT = {"width": 1280, "height": 800}
SNAPSHOTS = "playwright/.playwright-cli"
# The owner-only state has a size limit, so a long address must not reach it.
ADDRESS_LIMIT = 1024
# Page work only. Cookie, storage, saved state, network bodies, routing, code running,
# recording and session commands stay out, because they reach credentials or other browsers.
# A new tab would belong to no session, so tab-new stays out too.
COMMANDS = frozenset(
    {
        "goto", "click", "dblclick", "fill", "type", "press", "keydown", "keyup", "hover",
        "select", "check", "uncheck", "drag", "upload", "snapshot", "find", "eval",
        "dialog-accept", "dialog-dismiss", "resize", "go-back", "go-forward", "reload",
        "mousemove", "mousedown", "mouseup", "mousewheel", "screenshot", "tab-list",
        "tab-close", "tab-select",
    }
)  # fmt: skip
# The page tool refuses these two unless an alert is open, and saves no snapshot for them.
ANSWERS = frozenset({"dialog-accept", "dialog-dismiss"})
# Output names stay generated inside the state, so no option may choose a file or a session.
# JSON output carries the open tabs as one string, which the OPEN_TABS cut cannot reach.
OPTIONS = frozenset(
    {"--modifiers", "--submit", "--depth", "--boxes", "--type", "--full-page", "--hires",
     "--regex", "--raw"}
)  # fmt: skip
# The command line forces a full snapshot after actions. Console capture can be stopped: no known
# level matches "none", so the pinned tool records no console message. Recheck on a version change.
CONFIG = {"console": {"level": "none"}}
# One line of the page tool's tab list, such as "- 2: (current) [Title](https://...)".
TAB_LINE = re.compile(r"^- (\d+):( \(current\))? .*$", re.MULTILINE)
# The page tool's report of an open alert. A page that imitates it only gets its output refused.
DIALOG = re.compile(r'^- \["\w+" dialog with message "', re.MULTILINE)
ATTACHED = re.compile(r"^- [^\n]+:\n  - status: open\n  - browser-type: \w+ \(attached\)$", re.M)
FILLED = "BROWSER_PAGE_REFUSED: a credential field holds a value"
UNANSWERED = "BROWSER_PAGE_REFUSED: the page does not answer"
ALERT = "BROWSER_PAGE_REFUSED: an alert is open. Answer it with dialog-accept or dialog-dismiss"
ANSWERED = ". The page already got your answer to the last alert"
UNFILTERED = "BROWSER_STATE_OUTDATED: close the state and start again"
TAB_LOST = "BROWSER_TAB_LOST: this session's own tab is gone. Close the state and start again"


def start(url: str, profile: str, private_display: bool = False) -> dict:
    origin, path = https_url(url)
    if not PAGE_ENTRY.is_file():
        raise ValueError("BROWSER_PREREQUISITE: run task browser:install")
    node()
    runtime = state.runtime(profile)
    root = None
    try:
        with lock.locked(runtime):
            # Two first starts of one profile would otherwise seed it at the same time.
            folder = state.profile(profile)
            root = Path(tempfile.mkdtemp(prefix=PREFIX, dir=TEMP_ROOT)).resolve()
            address = (origin + path)[:ADDRESS_LIMIT]
            save(root, {"worktree": str(workspace()), "address": address, "profile": profile})
            open_keeper(runtime, folder, private_display)
            attach(root)
        # The attached session keeps Chrome open, so a slow page holds no other session.
        load(root, url)
    except (ValueError, OSError) as error:
        if root is None:
            raise
        raise ValueError(f"{error}; {abandon(root, runtime)}") from None
    return {
        "result": "BROWSER_READY",
        "state": str(root),
        "profile": profile,
        "url": metadata(root)["address"],
    }


def open_keeper(runtime: Path, folder: Path, private_display: bool) -> None:
    opened = keeper_open(runtime)
    if opened:
        return
    if opened is False:
        lock.stop_stale(folder, DAEMON)
    # A display an interrupted session left behind has no Chrome any more.
    display.stop(runtime)
    display.check(private_display)
    env = display.start(runtime) if private_display else {}
    arguments = ["open", "--persistent", f"--profile={folder}", "--browser=chrome", "--headed"]
    before = focus.front()
    try:
        done = keeper(runtime, [*arguments, "about:blank"], env)
    finally:
        focus.restore(before, folder)
    if done.returncode:
        raise ValueError(f"BROWSER_START_FAILED: Chrome did not open the profile: {failure(done)}")


def attach(root: Path) -> None:
    """Open the session's own tab and attach a page tool session that holds only this tab."""
    data = {**metadata(root), "tab_unproven": True}
    save(root, data)
    data["own"] = request(root, {"action": "open", "viewport": VIEWPORT})["target"]
    del data["tab_unproven"]
    save(root, data)
    config = {**CONFIG, "browser": {"initPage": [str(state.script("own-tabs.cjs"))]}}
    arguments = ["attach", KEEPER, "--session=" + SESSION]
    env = {"BROWSER_OWN_TAB": data["own"]}
    done = tool(root / "playwright", runtime_of(root), arguments, env, config)
    if done.returncode:
        raise ValueError(f"BROWSER_START_FAILED: {failure(done)}")
    # The keeper's first tab belongs to no session, so a single tab proves that the filter works.
    if len(tabs(root)) != 1:
        raise ValueError("BROWSER_START_FAILED: the page tool still holds other tabs")
    save(root, {**data, "filtered": True})


def load(root: Path, url: str) -> None:
    result = request(root, {"action": "load", "url": url}).get("result")
    if result != "LOADED":
        raise ValueError(f"BROWSER_START_FAILED: {TAB_LOST if result == 'PAGE_LOST' else result}")
    shutil.rmtree(root / SNAPSHOTS, ignore_errors=True)
    try:
        guard(root, metadata(root))
    except ValueError as error:
        raise ValueError(f"BROWSER_PAGE_NOT_REACHED: {error}") from None


def tabs(root: Path) -> dict[int, bool]:
    """The page tool's tab numbers, each with whether it is the current tab."""
    done = session(root, ["tab-list"])
    if done.returncode:
        raise ValueError(UNANSWERED)
    return {int(m.group(1)): bool(m.group(2)) for m in TAB_LINE.finditer(done.stdout)}


def filtered(data: dict) -> None:
    """Refuse a state of an earlier release, whose page tool holds every session's tabs."""
    if data.get("filtered") is not True:
        raise ValueError(UNFILTERED)


def request(root: Path, payload: dict) -> dict:
    """Ask the page helper, which acts only on the state's own tab and its popups."""
    data = metadata(root)
    if payload["action"] not in {"open", "close"}:
        filtered(data)
    full = {"own": data.get("own"), **payload}
    full.update(socket=socket(root), library=str(LIBRARY))
    return protocol_request(root, node(), full)


def tool(
    work: Path,
    runtime: Path,
    arguments: list[str],
    extra: dict[str, str] | None = None,
    config: dict = CONFIG,
) -> subprocess.CompletedProcess:
    """Run the pinned page tool with the profile's sockets and lists and output in work."""
    if not PAGE_ENTRY.is_file():
        raise ValueError("BROWSER_PREREQUISITE: run task browser:install")
    for directory in (work, work / "tmp", work / ".playwright"):
        private_directory(directory)
    _configuration(work / ".playwright/cli.config.json", config)
    env = {
        **environment(work),
        "TMPDIR": str(work / "tmp"),
        # Each profile has its own sockets and session lists, so two keepers never meet.
        "PWTEST_SOCKETS_DIR": str(runtime / "sockets"),
        "PWTEST_DAEMON_SESSION_DIR": str(runtime / "daemon"),
        "PWTEST_SERVER_REGISTRY": str(runtime / "registry"),
        # Chrome discovery needs the real HOME, so its global page tool settings are replaced.
        "PWTEST_CLI_GLOBAL_CONFIG": str(work),
        "NO_UPDATE_NOTIFIER": "1",
    }
    if extra:
        env.pop("WAYLAND_DISPLAY", None)
        env.update(extra)
    try:
        done = subprocess.run(
            [str(node()), str(PAGE_ENTRY), *arguments],
            capture_output=True,
            text=True,
            cwd=work,
            env=env,
            timeout=SECONDS,
            umask=0o077,
        )
    except OSError, subprocess.TimeoutExpired:
        raise ValueError("BROWSER_PAGE_TOOL_FAILED: the page outcome is unknown") from None
    if len(done.stdout) > 1024 * 1024:
        raise ValueError("BROWSER_PAGE_TOOL_FAILED: output exceeds the limit")
    return done


def keeper(
    runtime: Path, arguments: list[str], extra: dict[str, str] | None = None
) -> subprocess.CompletedProcess:
    return tool(runtime / "keeper", runtime, ["-s=" + KEEPER, *arguments], extra)


def keeper_open(runtime: Path) -> bool | None:
    """Whether the profile's keeper answers, or None when the page tool could not list it."""
    listed = tool(runtime / "keeper", runtime, ["list"])
    if listed.returncode:
        return None
    return f"- {KEEPER}:\n  - status: open" in listed.stdout


def page_tool(root: Path, arguments: list[str]) -> subprocess.CompletedProcess:
    return tool(root / "playwright", runtime_of(root), arguments)


def session(root: Path, arguments: list[str]) -> subprocess.CompletedProcess:
    return page_tool(root, ["-s=" + SESSION, *arguments])


def allowed(arguments: list[str]) -> str:
    if not arguments or arguments[0] not in COMMANDS:
        raise ValueError("BROWSER_COMMAND_REFUSED")
    # A leading dash followed by a digit is a negative number, such as a scroll distance.
    switches = [a for a in arguments[1:] if a.startswith("-") and not a[1:2].isdigit()]
    if any(a.split("=")[0] not in OPTIONS for a in switches):
        raise ValueError("BROWSER_OPTION_REFUSED")
    if arguments[0] == "goto" and len(arguments) > 1:
        https_url(arguments[1])
    return arguments[0]


def page(root: Path, arguments: list[str]) -> subprocess.CompletedProcess:
    command = allowed(arguments)
    # The page tool saves a snapshot after every action, so it never runs while a credential
    # field holds a value. The check uses the page helper, not the page tool.
    data = metadata(root)
    if command in ANSWERS:
        # An open alert stops the page, so this check could only time out.
        filtered(data)
    else:
        guard(root, data)
    if command == "tab-close":
        arguments = ["tab-close", str(popup(root, arguments[1:]))]
    done = session(root, arguments)
    # An action can make Chrome reveal a saved password, so its snapshot and output are withheld.
    try:
        if DIALOG.search(done.stdout):
            raise ValueError(ALERT)
        guard(root, data)
    except (ValueError, OSError) as error:
        shutil.rmtree(root / SNAPSHOTS, ignore_errors=True)
        if command in ANSWERS and not done.returncode:
            raise ValueError(f"{error}{ANSWERED}") from None
        raise
    done.stdout = hide(OPEN_TABS.sub("", done.stdout))
    if done.returncode:
        done.stdout += hide(OPEN_TABS.sub("", done.stderr))
    return done


def popup(root: Path, arguments: list[str]) -> int:
    """The named or current popup. The own tab is always the first one and ends with the state."""
    listed = tabs(root)
    if arguments:
        number = int(arguments[0]) if arguments[0].isdecimal() else 0
    else:
        number = next((i for i, selected in listed.items() if selected), 0)
    if not number or number not in listed:
        raise ValueError("BROWSER_COMMAND_REFUSED: close one of this session's own popups")
    return number


def guard(root: Path, data: dict) -> None:
    """Refuse the page tool unless the own pages answer and hold no credential value."""
    fields = ['input[autocomplete="one-time-code"]', *data.get("credential_fields", [])]
    selectors = ["input[type=password]", *fields]
    try:
        reply = request(root, {"action": "filled", "selectors": selectors})
    except ValueError as error:
        if "OPERATION_FAILED" in str(error):
            raise ValueError(UNANSWERED) from None
        raise
    result = reply.get("result")
    if result == "PAGE_LOST":
        raise ValueError(TAB_LOST)
    if result != "EMPTY":
        raise ValueError(FILLED if result == "FILLED" else UNANSWERED)
    if "address" in reply:
        data["address"] = reply["address"]
        save(root, data)


def attached(runtime: Path) -> int | None:
    """How many states of the profile hold a page tool session, or None when the list failed."""
    listed = tool(runtime / "keeper", runtime, ["list", "--all"])
    if listed.returncode:
        return None
    return len(ATTACHED.findall(listed.stdout.split("### Browser servers")[0]))


def teardown(root: Path, data: dict, runtime: Path) -> bool:
    """Close the state's pages and session, and Chrome and its display after the last state.

    Runs under the profile lock. Returns whether own tabs may remain in a Chrome still open.
    """
    listed = page_tool(root, ["list"])
    if listed.returncode:
        raise ValueError("BROWSER_CLOSE_UNCONFIRMED")
    left = bool(data.get("tab_unproven"))
    # The helper reaches Chrome through the keeper, so own tabs close even without the session.
    if data.get("own"):
        try:
            request(root, {"action": "close"})
        except ValueError:
            left = True
    joined = f"- {SESSION}:\n  - status: open" in listed.stdout
    if joined and session(root, ["detach"]).returncode:
        raise ValueError("BROWSER_CLOSE_UNCONFIRMED")
    if attached(runtime) == 0:
        closed = keeper_open(runtime) is False or not keeper(runtime, ["close"]).returncode
        # The display holds the Chrome, so it stops even when the keeper did not answer.
        display.stop(runtime)
        if not closed:
            raise ValueError("BROWSER_CLOSE_UNCONFIRMED: the profile's Chrome did not close")
        left = False
    return left


def abandon(root: Path, runtime: Path) -> str:
    """Remove the state of a failed start, unless its tab may still be open, and say which."""
    try:
        with lock.locked(runtime):
            if not teardown(root, metadata(root), runtime):
                remove(root)
                return "the state is closed"
    except ValueError, OSError:
        pass
    finally:
        # The attach, tab and teardown output can name another session's page.
        shutil.rmtree(root / SNAPSHOTS, ignore_errors=True)
    return f"retain state {root} for cleanup"


def close(root: Path) -> dict:
    data = metadata(root)
    runtime = runtime_of(root)
    with lock.locked(runtime):
        left = teardown(root, data, runtime)
        remove(root)
    if not left:
        return {"result": "BROWSER_CLOSED"}
    tab = data.get("address", "A tab of this state")
    return {
        "result": "BROWSER_CLOSED",
        "tabs_left": f"{tab} may still be open in the profile's Chrome. Tell the operator",
    }
