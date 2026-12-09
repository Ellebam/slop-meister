"""A Claude start follows Orca's account switcher by the rule of Orca's own `claude` function."""

from pathlib import Path

import pytest

from slopmeister import paths
from slopmeister.errors import SlopmeisterError
from slopmeister.launch import workspace
from slopmeister.launch.model import Launch, Stop

STORE = "CLAUDE_CONFIG_DIR"
POINTER = "ORCA_CLAUDE_PROFILE_POINTER"
INJECTED = "ORCA_CLAUDE_INJECTED_CONFIG_DIR"
USER = "ORCA_CLAUDE_USER_CONFIG_DIR"


@pytest.fixture
def homes(tmp_path, monkeypatch):
    """Two account homes, the operator's own store and a pointer file Orca would write."""
    for name in ("first", "second", "own"):
        (tmp_path / name).mkdir()
    monkeypatch.setenv(POINTER, str(tmp_path / "selected-host"))
    return tmp_path


def _select(homes, text: str) -> None:
    (homes / "selected-host").write_text(text.format(root=homes))


@pytest.mark.parametrize(
    ("selection", "env", "expected"),
    [
        # A terminal on System default starts on the account selected now.
        ("{root}/first\n", {}, ("first", True)),
        # A dispatcher that runs on the first account starts workers on the second.
        ("{root}/second\n", {STORE: "{root}/first", INJECTED: "{root}/first"}, ("second", True)),
        # The operator's own store wins, also where Orca injected another one earlier.
        ("{root}/first\n", {STORE: "{root}/own"}, ("own", False)),
        ("{root}/first\n", {STORE: "{root}/own", INJECTED: "{root}/second"}, ("own", False)),
        # Orca recorded this store as the terminal's own, so the selection replaces it.
        ("{root}/first\n", {STORE: "{root}/own", USER: "{root}/own/"}, ("first", True)),
        # System default drops the account Orca injected and restores the terminal's own store.
        ("", {STORE: "{root}/first", INJECTED: "{root}/first"}, (None, False)),
        (
            "\n",
            {STORE: "{root}/first", INJECTED: "{root}/first", USER: "{root}/own"},
            ("own", False),
        ),
        # Orca removes the file when it manages no account.
        (None, {STORE: "{root}/first", INJECTED: "{root}/first"}, (None, False)),
        (None, {}, (None, False)),
    ],
)
def test_store_follows_orcas_rule(homes, monkeypatch, selection, env, expected):
    """Bug: a launch line bypasses Orca's function and starts Claude on another account."""
    if selection is not None:
        _select(homes, selection)
    for name, value in env.items():
        monkeypatch.setenv(name, value.format(root=homes))
    name, switched = expected
    assert paths.claude_store(homes) == (homes / name if name else None, switched)


def test_no_selection_and_a_relative_store(homes, monkeypatch):
    """Bug: a start without Orca's selection changes, or a relative store loses its base."""
    monkeypatch.delenv(POINTER)
    assert paths.claude_store(homes) == (None, False)
    monkeypatch.setenv(STORE, "own")
    assert paths.claude_store(homes) == ((homes / "own").resolve(), False)
    monkeypatch.setenv(STORE, "")
    with pytest.raises(SlopmeisterError, match="CLAUDE_CONFIG_DIR is empty"):
        paths.claude_store(homes)


def test_a_bot_chat_follows_a_switch_made_after_it_started(homes, monkeypatch):
    """Bug: a bot chat started on one account launches its workers on that stale account."""
    monkeypatch.setenv(STORE, str(homes / "first"))
    monkeypatch.setenv(INJECTED, str(homes / "first"))
    _select(homes, "{root}/second\n")
    env = paths.claude_env(homes)
    assert env[STORE] == env[INJECTED] == str(homes / "second")
    # Wrong input: a store that differs from Orca's mark is the operator's own and wins.
    monkeypatch.setenv(STORE, str(homes / "own"))
    env = paths.claude_env(homes)
    assert env[STORE] == str(homes / "own") and INJECTED not in env


def test_system_default_clears_both_account_keys(homes, monkeypatch):
    """Bug: a child keeps the previous account's mark and takes it for Orca's choice."""
    monkeypatch.setenv(STORE, str(homes / "first"))
    monkeypatch.setenv(INJECTED, str(homes / "first"))
    _select(homes, "")
    env = paths.claude_env(homes, {**paths.os.environ, "OTHER": "kept"})
    assert STORE not in env and INJECTED not in env and env["OTHER"] == "kept"


def test_pointer_below_the_home_folder_is_expanded(homes, monkeypatch):
    """Bug: Orca's `~/` pointer spelling reads as a missing file and selects System default."""
    monkeypatch.setenv("HOME", str(homes))
    monkeypatch.setenv(POINTER, "~/selected-host")
    _select(homes, "{root}/first\n")
    assert paths.claude_store(homes) == (homes / "first", True)
    # Wrong input: the start comes from another HOME than this process's own.
    (homes / "other").mkdir()
    (homes / "other/selected-host").write_text(f"{homes}/second\n")
    env = {"HOME": str(homes / "other"), POINTER: "~/selected-host"}
    assert paths.claude_store(homes, env=env) == (homes / "second", True)


@pytest.mark.parametrize("selection", ["{root}/gone\n", "first\n", "{root}/selected-host\n"])
def test_unusable_selection_stops_and_names_it(homes, selection):
    """Bug: a selection without its folder falls back silently to another account."""
    _select(homes, selection)
    with pytest.raises(SlopmeisterError, match="not an existing directory.*in Orca") as stop:
        paths.claude_store(homes)
    assert selection.format(root=homes).strip("\n") in str(stop.value)


@pytest.mark.parametrize(
    ("control", "shown", "exists"),
    [("\x1b[2J", "\\x1b[2J", False), ("\x00", "\\x00", False), ("\x1b[2J", "\\x1b[2J", True)],
)
def test_a_selection_with_a_control_character_stops_and_is_shown_escaped(
    homes, control, shown, exists
):
    """Bug: a control sequence in a selected name reaches the terminal, also from a real folder."""
    if exists:
        (homes / f"first{control}").mkdir()
    _select(homes, "{root}/first" + control)
    with pytest.raises(SlopmeisterError, match="non-printable character") as stop:
        paths.claude_store(homes)
    assert control not in str(stop.value) and f"first{shown}" in str(stop.value)


@pytest.mark.timeout(10)
@pytest.mark.parametrize("kind", ["folder", "pipe", "oversized"])
def test_unreadable_pointer_stops_without_blocking(homes, kind):
    """Bug: a pointer that cannot be read counts as System default, or blocks every start."""
    pointer = homes / "selected-host"
    if kind == "folder":
        pointer.mkdir()
    elif kind == "pipe":
        paths.os.mkfifo(pointer)
    else:
        pointer.write_text(str(homes / "first") + "/" * paths.SELECTION_BYTES)
    with pytest.raises(SlopmeisterError, match="cannot read Orca's Claude account selection"):
        paths.claude_store(homes)


def test_abandon_never_reads_the_selection(homes):
    """Bug: an unusable selection blocks the abandon of a worker, which starts no session."""
    _select(homes, "{root}/gone\n")
    launch = Launch("example-client", "example-client-one", "/repo")
    launch.claude_wt = homes
    with pytest.raises(Stop, match="not an existing directory"):
        workspace.claude_store(launch)
    launch.abandon = True
    workspace.claude_store(launch)
    assert launch.claude_root is None


@pytest.mark.parametrize("system", ["linux", "darwin"])
@pytest.mark.parametrize("resume", ["", "0b9d7c1e-6a51-4f3c-9d55-2c1e6a3f8b10"])
def test_a_start_outside_an_orca_terminal_reads_orcas_selection_file(
    homes, monkeypatch, system, resume
):
    """Bug: a fresh launch from a bot or a plain shell starts on the default login."""
    monkeypatch.delenv(POINTER)
    monkeypatch.setenv(paths.PLATFORM_VARIABLE, system)
    monkeypatch.setenv("XDG_CONFIG_HOME", str(homes / "config"))
    selection = paths.claude_selection(Path.home())
    selection.parent.mkdir(parents=True)
    selection.write_text(f"{homes}/second\n")
    launch = Launch("example-client", "example-client-one", "/repo")
    launch.claude_wt, launch.resume = homes, resume
    workspace.claude_store(launch)
    assert (launch.claude_root, launch.claude_switched) == (homes / "second", True)


def test_a_launch_keeps_the_override_it_read_as_an_absolute_path(homes, monkeypatch):
    """Bug: a launch read the override and left it behind, so its worker read another file."""
    monkeypatch.chdir(homes)
    monkeypatch.setenv(POINTER, "selected-host")
    _select(homes, "{root}/first\n")
    launch = Launch("example-client", "example-client-one", "/repo")
    launch.claude_wt = homes / "own"
    workspace.claude_store(launch)
    assert (launch.claude_root, launch.claude_pointer) == (homes / "first", homes / "selected-host")
    # Without an override the worker reads the pointer of the terminal Orca opens for it.
    monkeypatch.delenv(POINTER)
    plain = Launch("example-client", "example-client-two", "/repo")
    plain.claude_wt = homes / "own"
    workspace.claude_store(plain)
    assert plain.claude_pointer is None
