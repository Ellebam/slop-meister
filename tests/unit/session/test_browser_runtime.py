"""Page commands stay inside their allowlist and inside this session's own tab of the profile."""

import json

import pytest

from slopmeister.session import browser_runtime as runtime
from slopmeister.session import browser_state as state
from tests.support.browser import commands

SAVED = "playwright/.playwright-cli"
OTHER = "- 0: [Other plot](https://other.example/private)\n"


@pytest.mark.parametrize("url", ["http://example.com", "https://u:p@example.com", "file:///x"])
def test_destination_requires_https_without_embedded_credentials(url):
    with pytest.raises(ValueError, match="URL_REFUSED"):
        runtime.https_url(url)


def test_foreign_or_linked_state_is_refused(root):
    root.chmod(0o755)
    with pytest.raises(ValueError, match="STATE_REFUSED"):
        runtime.owned(str(root))
    root.chmod(0o700)
    original = root / "owner.json"
    original.rename(root / "other")
    original.symlink_to(root / "other")
    with pytest.raises(ValueError, match="STATE_REFUSED"):
        runtime.owned(str(root))


@pytest.mark.parametrize(
    ("command", "reason"),
    [
        (["cookie-list"], "COMMAND_REFUSED"),
        (["localstorage-get", "token"], "COMMAND_REFUSED"),
        (["state-save"], "COMMAND_REFUSED"),
        (["request-body", "1"], "COMMAND_REFUSED"),
        (["route", "**"], "COMMAND_REFUSED"),
        (["run-code", "1"], "COMMAND_REFUSED"),
        (["attach", "keep"], "COMMAND_REFUSED"),
        (["detach"], "COMMAND_REFUSED"),
        (["open", "https://example.com/"], "COMMAND_REFUSED"),
        (["tab-new", "https://example.com/"], "COMMAND_REFUSED"),
        (["close"], "COMMAND_REFUSED"),
        ([], "COMMAND_REFUSED"),
        (["screenshot", "--filename=/etc/passwd"], "OPTION_REFUSED"),
        (["snapshot", "--filename", "../../outside.yml"], "OPTION_REFUSED"),
        (["eval", "() => 1", "--config=/tmp/other.json"], "OPTION_REFUSED"),
        (["click", "e1", "-s=keep"], "OPTION_REFUSED"),
        (["mousewheel", "0", "-500", "--filename=x"], "OPTION_REFUSED"),
        (["tab-list", "--json"], "OPTION_REFUSED"),
        (["goto", "file:///etc/passwd"], "URL_REFUSED"),
    ],
)
def test_page_commands_outside_the_allowlist_start_nothing(root, chrome, command, reason):
    with pytest.raises(ValueError, match=reason):
        runtime.page(root, command)
    assert chrome.calls == [] and chrome.helper == []


def test_page_tool_keeps_its_files_in_the_state_and_its_lists_in_the_profile(
    root, chrome, monkeypatch
):
    monkeypatch.setenv("BROWSER_LOGIN_PASSWORD", "dummy-private-value")
    runtime.page(root, ["goto", "https://example.com/"])
    argv, options = chrome.calls[0]
    assert argv == ["-s=" + runtime.SESSION, "goto", "https://example.com/"]
    profile = state.RUNTIME / "test"
    assert options["cwd"] == root / "playwright"
    assert options["env"]["PWTEST_SOCKETS_DIR"] == str(profile / "sockets")
    assert options["env"]["PWTEST_DAEMON_SESSION_DIR"] == str(profile / "daemon")
    assert options["env"]["PWTEST_SERVER_REGISTRY"] == str(profile / "registry")
    assert options["env"]["PWTEST_CLI_GLOBAL_CONFIG"] == str(root / "playwright")
    assert options["env"]["TMPDIR"] == str(root / "playwright/tmp")
    assert "dummy-private-value" not in json.dumps(options["env"])
    for folder in (root / "playwright", profile, state.RUNTIME):
        assert folder.stat().st_mode & 0o777 == 0o700
    config = json.loads((root / "playwright/.playwright/cli.config.json").read_text())
    assert config == {"console": {"level": "none"}}, "page console capture must stay off"


ANSWERS = ["dialog-accept", "dialog-dismiss"]


@pytest.mark.parametrize("command", [[name] for name in sorted(runtime.COMMANDS - {*ANSWERS})])
@pytest.mark.parametrize("reply", ["FILLED", "PAGE_OPERATION_FAILED"])
def test_no_page_command_runs_while_a_password_field_holds_a_value_even_before_any_fill(
    root, chrome, command, reply
):
    runtime.save(root, {**runtime.metadata(root), "credential_fields": ["#user"]})
    chrome.answers["filled"] = {"result": reply}
    with pytest.raises(ValueError, match="PAGE_REFUSED"):
        runtime.page(root, command)
    assert chrome.calls == [], "the page tool saves a snapshot"
    assert chrome.helper == [
        {
            "action": "filled",
            "selectors": ["input[type=password]", 'input[autocomplete="one-time-code"]', "#user"],
        }
    ]


def test_a_password_revealed_by_an_action_withholds_its_output_and_snapshot(root, chrome):
    chrome.replies["click"] = (0, "### Page\nprivate output\n")
    chrome.answers["filled"] = [{"result": "EMPTY"}, {"result": "FILLED"}]
    saved = root / SAVED
    saved.parent.mkdir(mode=0o700, exist_ok=True)
    saved.mkdir(mode=0o700)
    (saved / "page.yml").write_text("revealed password")
    with pytest.raises(ValueError, match="PAGE_REFUSED: a credential field holds a value"):
        runtime.page(root, ["click", "e1"])
    assert commands(chrome.calls) == ["click"] and not saved.exists()


@pytest.mark.parametrize("command", ANSWERS)
@pytest.mark.parametrize("code", [0, 1])
def test_an_answer_runs_unchecked_but_its_output_waits_for_the_check(root, chrome, command, code):
    """An open alert stops the page, so the check before the answer could never end."""
    chrome.replies[command] = (code, "private output")
    chrome.answers["filled"] = {"result": "FILLED"}
    with pytest.raises(ValueError) as error:
        runtime.page(root, [command])
    assert commands(chrome.calls) == [command] and len(chrome.helper) == 1
    # Without this sentence the session could answer the next alert by mistake.
    assert str(error.value) == runtime.FILLED + ("" if code else runtime.ANSWERED)


@pytest.mark.parametrize("command", ANSWERS)
def test_an_answer_never_reaches_the_tabs_of_an_earlier_release(root, chrome, command):
    record = runtime.metadata(root)
    del record["filtered"]
    runtime.save(root, record)
    with pytest.raises(ValueError, match="BROWSER_STATE_OUTDATED"):
        runtime.page(root, [command])
    assert chrome.calls == []


def modal(state):
    return f"### Page\n### Modal state\n- [{state}]: can be handled by a command\n"


def test_an_action_that_opens_an_alert_is_refused_without_its_text(root, chrome):
    chrome.replies["click"] = (0, modal('"confirm" dialog with message "private\ntext"'))
    saved = root / SAVED
    saved.parent.mkdir(mode=0o700, exist_ok=True)
    saved.mkdir(mode=0o700)
    with pytest.raises(ValueError) as error:
        runtime.page(root, ["click", "e1"])
    assert str(error.value) == runtime.ALERT
    assert not saved.exists() and len(chrome.helper) == 1


def test_an_open_file_chooser_is_no_alert(root, chrome):
    chrome.replies["click"] = (0, modal("File chooser"))
    assert "File chooser" in runtime.page(root, ["click", "e1"]).stdout


def test_every_reply_drops_the_open_tabs_of_other_sessions(root, chrome):
    chrome.replies["snapshot"] = (
        0,
        f"### Open tabs\n{OTHER}{chrome.tabs}### Page\n- Page Title: Mine\n",
    )
    output = runtime.page(root, ["snapshot"]).stdout
    assert "other.example" not in output and "Other plot" not in output
    assert "Page Title: Mine" in output


POPUP = "- 0: [Mine](https://a.example/)\n- 1: (current) [Popup](https://c.example/)\n"


@pytest.mark.parametrize("index", ["0", "2", "-1", "none", ""])
def test_tab_close_refuses_the_main_tab_and_a_number_that_names_no_popup(root, chrome, index):
    chrome.tabs = POPUP
    with pytest.raises(ValueError, match="close one of this session's own popups"):
        runtime.page(root, ["tab-close", index])
    assert commands(chrome.calls) == ["tab-list"]


@pytest.mark.parametrize("index", [[], ["1"]])
def test_tab_close_closes_the_current_or_named_popup(root, chrome, index):
    chrome.tabs = POPUP
    runtime.page(root, ["tab-close", *index])
    assert chrome.calls[-1][0] == ["-s=" + runtime.SESSION, "tab-close", "1"]


def test_tab_close_without_a_number_keeps_the_main_tab(root, chrome):
    with pytest.raises(ValueError, match="close one of this session's own popups"):
        runtime.page(root, ["tab-close"])
    assert commands(chrome.calls) == ["tab-list"]


def test_negative_numbers_are_data_not_options(root, chrome):
    runtime.page(root, ["mousewheel", "0", "-500"])
    assert chrome.calls[0][0][1:] == ["mousewheel", "0", "-500"]


@pytest.fixture
def sent(root, monkeypatch, profiles):
    """The requests that reach the page helper, with the profile's socket in place."""
    sockets = state.runtime("test") / "sockets/browser"
    sockets.mkdir()
    (sockets / "a.sock").touch()
    sent = []
    monkeypatch.setattr(runtime, "node", lambda: "node")
    monkeypatch.setattr(runtime, "protocol_request", lambda _r, _n, p: sent.append(p) or {})
    return sent


def test_every_helper_request_names_the_own_tab(root, sent):
    runtime.request(root, {"action": "fill", "steps": []})
    assert sent[0]["own"] == "T1" and sent[0]["socket"].endswith("/sockets/browser/a.sock")


@pytest.mark.parametrize("action", ["filled", "fill", "check", "load"])
def test_a_state_without_a_proven_tab_filter_reaches_no_page_but_closes(root, sent, action):
    """A state of an earlier release has a page tool that holds every session's tabs."""
    record = runtime.metadata(root)
    del record["filtered"]
    runtime.save(root, record)
    with pytest.raises(ValueError, match="BROWSER_STATE_OUTDATED: close the state and start"):
        runtime.request(root, {"action": action})
    assert sent == []
    # A new state opens its own tab before its filter is proven.
    for exempt in ("open", "close"):
        runtime.request(root, {"action": exempt})
    assert [payload["action"] for payload in sent] == ["open", "close"]


def test_a_lost_connection_is_named(root, profiles):
    with pytest.raises(ValueError, match="CONNECTION_LOST"):
        runtime.socket(root)


@pytest.mark.parametrize("failing", [False, True])
def test_page_output_hides_the_query_and_fragment_of_every_address(root, chrome, failing):
    authorize = "https://id.example/authorize?state=s1&login_hint=a%40b.example&code_challenge=c1"
    chrome.replies["eval"] = (
        int(failing),
        f'"{authorize}"\n- 0: [Back](https://app.example/cb#code=c2&id_token=t1)\n'
        "- 2: [Plain](https://a.example/path)\n"
        "- /url: /reset?login_hint=r1\n- /url: reset?code=r2\n- /url: #token=r3\n"
        '- 3: [Reset](/reset?code=r4)\n"https://a.example/cb?a)b&code=r5"\n',
    )
    output = runtime.page(root, ["eval", "() => location.href"]).stdout
    for value in ("s1", "a%40b", "c1", "c2", "t1", "r1", "r2", "r3", "r4", "r5"):
        assert value not in output
    assert '"https://id.example/authorize?hidden"' in output
    assert "(https://app.example/cb?hidden)" in output and "(https://a.example/path)" in output
    assert "/url: /reset?hidden" in output and "[Reset](/reset?hidden)" in output
