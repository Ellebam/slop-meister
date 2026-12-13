"""The Orca seam trusts what Orca reports about itself, never its bare ok."""

import json
from pathlib import Path
import subprocess

import pytest

from slopmeister.errors import SlopmeisterError
from slopmeister.launch import terminal

DOWN = {"app": {"running": False}, "runtime": {"reachable": False}}
UP = {"app": {"running": True}, "runtime": {"reachable": True}}


class Orca:
    """Answers each Orca command from a queue and records what was asked."""

    def __init__(self, **answers):
        self.answers = {key: list(value) for key, value in answers.items()}
        self.calls: list[list[str]] = []

    def run(self, args, **_):
        assert args[0] == terminal.binary() and args[-1] == "--json", args
        self.calls.append(args[1:-1])
        key = " ".join(args[1:3]) if args[1] in ("terminal", "repo", "worktree") else args[1]
        queue = self.answers.get(key, [])
        result = queue.pop(0) if queue else None
        if isinstance(result, Exception):
            raise result
        reply = {"ok": result is not None, "result": result}
        return subprocess.CompletedProcess(args, 0, json.dumps(reply), "")

    def asked(self, command: str) -> list[list[str]]:
        return [call for call in self.calls if " ".join(call).startswith(command)]


@pytest.fixture
def orca(monkeypatch):
    monkeypatch.delenv("PLOT_SESSION_ORCA", raising=False)

    def install(**answers):
        fake = Orca(**answers)
        monkeypatch.setattr(terminal.subprocess, "run", fake.run)
        return fake

    return install


def test_closed_app_is_opened_even_though_status_says_ok(orca):
    """Bug: `orca status` answers ok with the app closed, so a launch aimed at a dead app."""
    fake = orca(status=[DOWN, UP], open=[{}])
    assert terminal.ready()
    assert fake.asked("open") == [["open"]]


def test_orca_still_unreachable_after_open_is_not_ready(orca):
    """Bug: an unreachable Orca counted as usable and the launch failed instead of going manual."""
    orca(status=[DOWN, {"app": {"running": True}, "runtime": {"reachable": False}}], open=[{}])
    assert not terminal.ready()


def test_running_orca_is_not_reopened(orca):
    """Bug: every launch ran `orca open` and pulled Orca to the front."""
    fake = orca(status=[UP])
    assert terminal.ready()
    assert fake.asked("open") == []


def test_missing_cli_is_not_ready(monkeypatch):
    """Bug: a machine without Orca crashed the launcher instead of printing the line."""

    def missing(args, **_):
        raise FileNotFoundError(args[0])

    monkeypatch.setattr(terminal.subprocess, "run", missing)
    assert not terminal.ready()


def test_known_repository_is_not_added_again(orca):
    """Bug: every launch re-registered its repository in Orca."""
    fake = orca(
        **{"repo list": [{"repos": [{"path": "/r", "externalWorktreeVisibility": "show"}]}]}
    )
    terminal.register(Path("/r"))
    assert fake.asked("repo add") == [] and fake.asked("repo set") == []


SHOW = ["repo", "set", "--repo", "path:/r", "--external-worktree-visibility", "show"]


def test_hidden_repository_shows_its_worker_worktrees(orca):
    """Bug: Orca hides worktrees it did not create, so a running worker had no agent row and
    status and context recovery could not find it."""
    fake = orca(
        **{"repo list": [{"repos": [{"path": "/r", "externalWorktreeVisibility": "hide"}]}]}
    )
    terminal.register(Path("/r"))
    assert fake.asked("repo add") == [] and fake.asked("repo set") == [SHOW]


def test_unknown_repository_is_added(orca):
    """Bug: the first launch of a repository Orca had not seen found no workspace to open in,
    or a new repository took Orca's default that hides the worker's worktree."""
    fake = orca(**{"repo list": [{"repos": [{"path": "/other"}]}], "repo add": [{}]})
    terminal.register(Path("/r"))
    assert fake.asked("repo add") == [["repo", "add", "--path", "/r"]]
    assert fake.asked("repo set") == [SHOW]


def test_unknown_session_folder_is_added_as_a_folder(orca):
    """Orca refuses a Git-free session directory as a repository, a folder workspace takes it."""
    fake = orca(**{"repo list": [{"repos": []}], "repo add": [{}]})
    terminal.register(Path("/s/example-client-a"), folder=True)
    assert fake.asked("repo add") == [
        ["repo", "add", "--path", "/s/example-client-a", "--kind", "folder"]
    ]
    assert fake.asked("repo set") == []


def test_removal_lookup_and_drop_stay_on_the_local_orca(monkeypatch):
    """A paired-host selector or a doubled path must never aim a forced deletion elsewhere."""
    monkeypatch.delenv("PLOT_SESSION_ORCA", raising=False)
    monkeypatch.setattr(terminal.os, "access", lambda *_: True)
    monkeypatch.setenv("ORCA_ENVIRONMENT", "paired")
    monkeypatch.setenv("ORCA_PAIRING_CODE", "code")
    rows = [{"path": "/s/a", "id": "a"}, {"path": "/s/b", "id": "b1"}, {"path": "/s/b", "id": "b2"}]
    envs = []

    def run(args, **kwargs):
        envs.append(kwargs.get("env"))
        result = {"status": UP, "repo": {"repos": rows}}.get(args[1], {})
        return subprocess.CompletedProcess(args, 0, json.dumps({"ok": True, "result": result}), "")

    monkeypatch.setattr(terminal.subprocess, "run", run)
    assert terminal.repos() == {"/s/a": "a"}
    assert terminal.drop("a")
    assert len(envs) == 3 and all(env is not None and "HOME" in env for env in envs)
    assert not any("ORCA_ENVIRONMENT" in env or "ORCA_PAIRING_CODE" in env for env in envs)


def test_refused_listing_is_unknown_not_empty(orca, monkeypatch):
    """Bug: a refused listing read as an empty one, so removal skipped its sidebar notice."""
    monkeypatch.setattr(terminal.os, "access", lambda *_: True)
    orca(status=[UP], **{"repo list": [None]})
    assert terminal.repos() is None


def test_forget_removes_by_id_once_orca_sees_the_checkout(orca, monkeypatch):
    """Bug: `worktree rm` ran before Orca saw the stand-in checkout, so the entry stayed."""
    monkeypatch.setattr(terminal, "SHOW_POLL", 0)
    fake = orca(**{"worktree show": [None, {}], "worktree rm": [{}]})
    assert terminal.forget("repo-1::/r/.worktrees/w")
    selector = ["--worktree", "id:repo-1::/r/.worktrees/w"]
    assert fake.asked("worktree show") == [["worktree", "show", *selector]] * 2
    assert fake.asked("worktree rm") == [["worktree", "rm", *selector, "--force"]]


def test_forget_removes_nothing_when_orca_never_sees_the_checkout(orca, monkeypatch):
    """Bug: a removal hung on an Orca that never listed the checkout."""
    monkeypatch.setattr(terminal, "SHOW_WAIT", 0)
    monkeypatch.setattr(terminal, "SHOW_POLL", 0)
    fake = orca()
    assert not terminal.forget("repo-1::/w")
    assert fake.asked("worktree rm") == []


def test_open_returns_the_runtime_handle(orca):
    """Bug: the handle was lost, so a later redispatch could not close the tab."""
    created = {"terminal": {"handle": "term_1"}}
    fake = orca(**{"terminal create": [created]})
    assert (
        terminal.create(Path("/w"), "example-client-a", "/bin/zsh -l '/s/example-client-a.command'")
        == "term_1"
    )
    args = [
        "--worktree",
        "path:/w",
        "--title",
        "example-client-a",
        "--command",
        "/bin/zsh -l '/s/example-client-a.command'",
    ]
    assert fake.asked("terminal create") == [["terminal", "create", *args]]


def test_lost_create_reply_has_a_timeout_reason(orca):
    """Bug: a timed-out create was treated as a handle and written as garbage."""
    orca(**{"terminal create": [subprocess.TimeoutExpired("orca", 30)]})
    with pytest.raises(SlopmeisterError, match="^timeout$"):
        terminal.create(Path("/w"), "example-client-a", "line")


def test_name_links_the_issue_only_when_there_is_one(orca):
    """Bug: an empty issue argument unlinked or broke the workspace naming."""
    fake = orca(**{"worktree set": [{}, {}]})
    assert terminal.name(Path("/w"), "example-client-a", "")
    assert terminal.name(Path("/w"), "example-client-a", "999")
    base = ["worktree", "set", "--worktree", "path:/w", "--display-name", "example-client-a"]
    assert fake.asked("worktree set") == [base, [*base, "--issue", "999"]]


def test_terminals_maps_handles_to_workspaces(orca):
    """Bug: `terminal show` still answers for a closed handle, only the list tells it is gone."""
    listed = {"terminals": [{"handle": "term_1", "worktreePath": "/w"}], "truncated": False}
    orca(**{"terminal list": [listed]})
    assert terminal.terminals() == {"term_1": "/w"}


def test_live_handles_survive_missing_or_conflicting_paths(orca):
    """Losing a live handle would allow another launch under the same name."""
    entries = [
        {"handle": "owner"},
        {"handle": "global", "worktreePath": ""},
        {"handle": "old", "worktreePath": "/w"},
        {"handle": "old", "worktreePath": "/other"},
    ]
    orca(**{"terminal list": [{"terminals": entries, "truncated": False}]})
    assert terminal.terminals() == {"owner": None, "global": "", "old": None}


def test_shutdown_calls_pass_the_remaining_budget_to_the_subprocess(monkeypatch):
    """The closure deadline must bound the real Orca calls, not just the polling sleeps."""
    budgets = []

    def run(args, **kwargs):
        budgets.append(kwargs["timeout"])
        result = {"terminals": [], "truncated": False}
        return subprocess.CompletedProcess(args, 0, json.dumps({"ok": True, "result": result}), "")

    monkeypatch.setattr(terminal.subprocess, "run", run)
    terminal.close("term_1", timeout=0.75)
    assert terminal.terminals(timeout=0.25) == {}
    assert budgets == [0.75, 0.25]


@pytest.mark.parametrize(
    "reply",
    [
        {"terminals": [], "truncated": True},
        {"truncated": False},
        {"terminals": [{"worktreePath": "/w"}], "truncated": False},
        ["invalid result"],
    ],
)
def test_incomplete_list_is_unreadable(orca, reply):
    """Bug: a handle beyond the list limit looked closed and closure reported success."""
    orca(**{"terminal list": [reply]})
    assert terminal.terminals() is None


def test_orca_refusal_is_a_failure(orca):
    """Bug: an `ok: false` reply counted as success, so a refused name looked applied."""
    orca(**{"worktree set": [None]})
    assert not terminal.name(Path("/w"), "example-client-a", "")


def test_override_points_every_call_at_the_named_binary(monkeypatch):
    """Bug: launcher subprocesses under test drove the operator's real Orca."""
    seen = []

    def run(args, **_):
        seen.append(args[0])
        return subprocess.CompletedProcess(args, 0, "{}", "")

    monkeypatch.setattr(terminal.subprocess, "run", run)
    monkeypatch.setenv("PLOT_SESSION_ORCA", "/scratch/orca")
    terminal.ready()
    assert seen and set(seen) == {"/scratch/orca"}


def test_orca_is_started_without_the_callers_agent_variables(monkeypatch):
    """Bug: Orca started from an agent inherited its session token and passed it to every tab."""
    monkeypatch.delenv("PLOT_SESSION_ORCA", raising=False)
    monkeypatch.setenv("CLAUDE_CODE_MESSAGING_TOKEN", "secret")
    monkeypatch.setenv("CODEX_SESSION_ID", "thread")
    monkeypatch.setenv("HOME", "/h")
    statuses, opened = [DOWN, UP], []

    def run(args, **kwargs):
        if args[1] == "open":
            opened.append(kwargs.get("env"))
        result = statuses.pop(0) if args[1] == "status" else {}
        return subprocess.CompletedProcess(args, 0, json.dumps({"ok": True, "result": result}), "")

    monkeypatch.setattr(terminal.subprocess, "run", run)
    assert terminal.ready()
    [env] = opened
    assert env is not None and env["HOME"] == "/h" and "PATH" in env
    assert "CLAUDE_CODE_MESSAGING_TOKEN" not in env and "CODEX_SESSION_ID" not in env


DESKTOP = (
    "DISPLAY",
    "WAYLAND_DISPLAY",
    "XDG_RUNTIME_DIR",
    "DBUS_SESSION_BUS_ADDRESS",
    "XAUTHORITY",
)


def test_a_closed_orca_on_linux_is_opened_with_the_desktop_session(monkeypatch):
    """Bug: Orca on Linux is started without its display and session bus, so no window opens."""
    seen: dict[str, str] = {}

    def run(args, env=None, **_):
        if args[1] == "open" and env is not None:
            seen.update(env)
        reply = {"ok": True, "result": DOWN if args[1] == "status" else {}}
        return subprocess.CompletedProcess(args, 0, json.dumps(reply), "")

    monkeypatch.setattr(terminal.subprocess, "run", run)
    for name in (*DESKTOP, "CODEX_SESSION_ID"):
        monkeypatch.setenv(name, "set")
    monkeypatch.setenv("SLOPMEISTER_PLATFORM", "linux")
    assert not terminal.ready()
    # An agent's own variables still never reach Orca, which hands its start environment on.
    assert set(DESKTOP) <= set(seen) and "HOME" in seen and "CODEX_SESSION_ID" not in seen
    seen.clear()
    monkeypatch.setenv("SLOPMEISTER_PLATFORM", "darwin")
    assert not terminal.ready()
    assert "HOME" in seen and not set(DESKTOP) & set(seen)


@pytest.mark.parametrize(
    ("reply", "confirmed"),
    [
        ({"close": {"handle": "old", "ptyKilled": True}}, True),
        ({"close": {"handle": "other", "ptyKilled": True}}, False),
        ({"close": {"handle": "old", "ptyKilled": False}}, False),
        ({"close": {"handle": "old", "ptyKilled": 1}}, False),
        ({"close": {"handle": "old"}}, False),
        ({}, False),
        (None, False),
        (subprocess.TimeoutExpired("orca", 1), False),
    ],
)
def test_only_a_matching_killed_terminal_can_confirm_a_stale_listing(orca, reply, confirmed):
    fake = orca(**{"terminal close": [reply]})
    assert terminal.close("old") is confirmed
    assert fake.calls == [["terminal", "close", "--terminal", "old"]]
