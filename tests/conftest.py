"""The layer is the directory. Every test gets the marker of the layer it sits in."""

import os
from pathlib import Path
import runpy
import shutil
import tempfile

from hypothesis import configuration, settings
import pytest

from slopmeister.install.preflight import directory_parent
from slopmeister.removal import remove_tree

LAYERS = ("unit", "integration", "native", "live")
LIVE_BOARD_GUARD = Path(__file__).parent / "support/live_board"

# Python children load sitecustomize from PYTHONPATH, so a fresh client interpreter refuses too.
os.environ["PYTHONPATH"] = os.pathsep.join(
    filter(None, (str(LIVE_BOARD_GUARD), os.environ.get("PYTHONPATH")))
)
runpy.run_path(str(LIVE_BOARD_GUARD / "sitecustomize.py"))
HOST_TOOLS = ("gh", "glab", "claude", "codex")
REACHED_STATUS = 97
STAND_IN = f"""#!/bin/sh
printf '%s\\n' "${{0##*/}} $*, from ${{PYTEST_CURRENT_TEST:-unknown}}" >> "${{0%/*}}/reached"
echo "TEST REACHED HOST TOOL ${{0##*/}}: give the test its own stand-in" >&2
exit {REACHED_STATUS}
"""


def _refuses_sessions(root: Path) -> bool:
    try:
        directory_parent(root / "session")
    except ValueError:
        return True
    return False


def pytest_configure(config: pytest.Config) -> None:
    """A launched worktree's TMPDIR is in its Git checkout, where sessions are refused."""
    fallback = Path("/tmp").resolve()
    # Pytest resolves the root before it creates fixtures, so the check uses the same path.
    if _refuses_sessions(Path(tempfile.gettempdir()).resolve()) and not _refuses_sessions(fallback):
        os.environ["TMPDIR"] = str(fallback)
        tempfile.tempdir = None
    configuration.set_hypothesis_home_dir(Path(tempfile.gettempdir()) / "slopmeister-hypothesis")
    settings.register_profile(
        "slopmeister",
        database=None,
        deadline=None,
        derandomize=True,
        max_examples=25,
    )
    settings.load_profile("slopmeister")


@pytest.fixture
def tmp_path(tmp_path, request):
    try:
        yield tmp_path
    finally:
        # Retained test repositories can strand linked worktrees below a worker's scratch.
        if not request.node.get_closest_marker("real_home") and tmp_path.exists():
            remove_tree(tmp_path)


@pytest.fixture(autouse=True)
def isolated_home(request, monkeypatch, tmp_path_factory):
    """Defaults follow a fresh home, even when a subject gives its child another HOME."""
    if request.node.get_closest_marker("real_home"):
        return
    home = tmp_path_factory.mktemp("home")
    monkeypatch.setenv("HOME", str(home))
    # The installed launcher pins HOME to its own location, so PATH must find a private copy.
    entry = home / ".local/bin/slopmeister-vault"
    entry.parent.mkdir(parents=True)
    shutil.copy2(Path(__file__).resolve().parents[1] / "plots/vault/bin/slopmeister-vault", entry)
    entry.chmod(0o700)
    monkeypatch.setenv("PATH", f"{entry.parent}{os.pathsep}{os.environ.get('PATH', '')}")
    for name in (
        "SLOPMEISTER_VAULT",
        "VAULT_GIT_DIR",
        "VAULTGIT",
        "VAULT_LOCK",
        "SLOPMEISTER_VAULT_LAUNCHER",
        "SLOPMEISTER_VAULT_LOCKED",
        "CODEX_HOME",
        "ORCA_USER_DATA_PATH",
        "CLAUDE_CONFIG_DIR",
        "ORCA_CLAUDE_PROFILE_POINTER",
        "ORCA_CLAUDE_INJECTED_CONFIG_DIR",
        "ORCA_CLAUDE_USER_CONFIG_DIR",
        "XDG_CONFIG_HOME",
        "XDG_STATE_HOME",
        "XDG_DATA_HOME",
        "XDG_CACHE_HOME",
    ):
        monkeypatch.delenv(name, raising=False)


@pytest.fixture(autouse=True)
def no_orca(monkeypatch, tmp_path_factory):
    """Removal tells Orca, so a test that names no stand-in reaches no Orca at all."""
    monkeypatch.setenv("PLOT_SESSION_ORCA", str(tmp_path_factory.getbasetemp() / "no-orca"))


@pytest.fixture(scope="session")
def host_tool_stand_ins(tmp_path_factory):
    """One folder for each test process, because a folder for each test costs scratch space."""
    directory = tmp_path_factory.mktemp("host-tools")
    for name in HOST_TOOLS:
        (directory / name).write_text(STAND_IN)
        (directory / name).chmod(0o700)
    return directory


@pytest.fixture(autouse=True)
def no_host_tools(request, monkeypatch):
    """An integration test that names no stand-in reaches a refusing one, never the host's tool.

    The record names the test that started each call. A background process can call after its
    test ended, and that record then fails a later test of the same process.
    """
    if not request.node.get_closest_marker("integration"):
        yield None
        return
    directory = request.getfixturevalue("host_tool_stand_ins")
    monkeypatch.setenv("PATH", f"{directory}{os.pathsep}{os.environ.get('PATH', '')}")
    reached = directory / "reached"
    yield reached
    if reached.exists():
        record = reached.read_text()[:300]
        reached.unlink()  # The next test of this process starts without the record.
        pytest.fail(f"reached a host tool without a stand-in: {record}")


def pytest_collection_modifyitems(config: pytest.Config, items: list[pytest.Item]) -> None:
    tests_root = Path(config.rootpath) / "tests"
    for item in items:
        layer = Path(item.path).relative_to(tests_root).parts[0]
        if layer not in LAYERS:
            raise pytest.UsageError(f"{item.path} is outside the four layers {LAYERS}")
        item.add_marker(getattr(pytest.mark, layer))
    live = [item for item in items if item.get_closest_marker("live")]
    if live and not any("tests/live" in arg for arg in config.args):
        # Live tests start paid sessions, so only a command naming tests/live collects them.
        config.hook.pytest_deselected(items=live)
        items[:] = [item for item in items if item not in live]


@pytest.fixture(autouse=True)
def no_live_board(monkeypatch, tmp_path_factory):
    """A board host runs its tests too, so the client's fallback settings name no real board."""
    absent = tmp_path_factory.getbasetemp() / "no-board.json"
    monkeypatch.setattr("slopmeister.session.board.HOST_CONFIG", absent)
