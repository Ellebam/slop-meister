"""Closing a predecessor signals only what its workspace owns, or stops with its closure state."""

from dataclasses import replace
import uuid

import pytest

from slopmeister.launch import closure
from slopmeister.launch.model import Launch, Stop
from slopmeister.session import launch_identity
from tests.unit.launch.closure_helpers import box_launch, make_box

CLAUDE, CODEX = ("claude", ".", False), ("codex", ".", False)
CLOSED, ABSENT = "plot-session: predecessor closed", "no predecessor, recovering existing workspace"
TERM, POLLED = ["term", "close"], 20 * ["sleep"]
ROWS = {
    "absent": (([], False, ""), ABSENT, []),
    "named": (([("claude", ".", True)], True, ""), CLOSED, TERM),
    "manual": (([CLAUDE], True, ""), CLOSED, TERM),
    "sibling": (([("claude", "../wt-other", False)], True, ""), ABSENT, []),
    "subdir": (([("claude", "sub", False)], True, ""), CLOSED, TERM),
    "ambiguous": (([CLAUDE, CLAUDE], True, ""), "(PIDs 4000, 4001)", []),
    "named-beside-manual": (
        ([("claude", ".", True), CLAUDE], True, ""),
        "(PIDs 4000, 4001)",
        [],
    ),
    "inspect-error": (([CLAUDE], True, "ps"), "cannot complete ps inspection", []),
    "cwd-failure": (([CLAUDE], True, "lsof"), "cannot determine identity or cwd", []),
    "orca-down": (([CLAUDE], True, "orca-down"), "Orca is unreachable", []),
    "no-handle-orca-down": (([CLAUDE], False, "orca-down"), CLOSED, ["term"]),
    "stale-pid": (([CLAUDE], True, "identity"), "PID identity changed", []),
    "timeout": (
        ([CLAUDE], True, "ignore-term"),
        "captured PID 4000 did not stop",
        ["term", *POLLED],
    ),
    "wrong-tool": (([("agy", ".", False)], True, ""), "process occupies", []),
    "codex-standalone": (([CODEX], True, ""), CLOSED, TERM),
    "terminal-error": (([CLAUDE], True, "close"), "old-terminal did not close", [*TERM, *POLLED]),
    "already-closed": (([CLAUDE], False, ""), CLOSED, ["term"]),
}


@pytest.mark.parametrize("case", ROWS.values(), ids=ROWS.keys())
def test_closure_decisions(tmp_path, monkeypatch, capsys, case):
    """Bug: closure signals a stranger, trusts a failed inspection, or hides a partial closure."""
    row, outcome, events = case
    box = make_box(tmp_path, monkeypatch, row)
    try:
        closure.close(box_launch(box))
        said = capsys.readouterr().out
    except Stop as stop:
        said = stop.text
        attempted = "was attempted and may be incomplete" if events else "was not attempted"
        assert f"no replacement started; predecessor closure {attempted}" in said
        assert "retry the same name with --redispatch" in said
    assert outcome in said
    assert box.events == events
    assert "other" in box.terminals


@pytest.mark.parametrize("delay", [1, 10])
def test_delayed_terminal_closure_finishes_without_a_retry(tmp_path, monkeypatch, delay):
    """A normally closing terminal can remain listed until the final deadline check."""
    box = make_box(tmp_path, monkeypatch, ([CODEX], True, "close"))

    def listing(**_):
        if box.clock >= delay:
            box.terminals.pop("old-terminal", None)
        return dict(box.terminals)

    monkeypatch.setattr(closure.terminal, "terminals", listing)
    closure.close(box_launch(box))
    assert box.clock == delay and box.signals == [4000]
    assert box.events.count("close") == 1 and "other" in box.terminals
    assert not (tmp_path / "state/example-client-old.orca").exists()


def test_slow_unknown_terminal_checks_have_one_deadline(tmp_path, monkeypatch):
    """An unresponsive Orca must not multiply its subprocess timeout by the poll count."""
    box = make_box(tmp_path, monkeypatch, ([CODEX], True, "close"))
    budgets = []

    def listing(*, timeout=30):
        budgets.append(timeout)
        box.clock += timeout
        return None

    monkeypatch.setattr(closure.terminal, "terminals", listing)
    with pytest.raises(Stop, match="old-terminal did not close"):
        closure._close_terminal(closure.Closure(box_launch(box)), "old-terminal")
    assert budgets == [10, 0.5] and box.clock == 10.5
    assert (tmp_path / "state/example-client-old.orca").is_file()


def test_descendants_are_recorded_then_stopped_deepest_first(tmp_path, monkeypatch):
    """Bug: closing the client left its child or grandchild alive after reparenting."""
    box = make_box(tmp_path, monkeypatch, ([CLAUDE], False, ""))
    box.alive[4001] = ("python", str(box.wt), False)
    box.alive[4002] = ("sleep", str(box.wt), False)
    box.parents.update({4001: 4000, 4002: 4001})
    closure.close(box_launch(box))
    assert box.signals == [4002, 4001, 4000]


def test_unsignallable_descendant_refuses_before_any_signal(tmp_path, monkeypatch):
    """Bug: a foreign-uid descendant crashed closure after siblings had been killed."""
    box = make_box(tmp_path, monkeypatch, ([CLAUDE], False, ""))
    box.alive[4001] = ("python", str(box.wt), False)
    box.parents[4001] = 4000
    box.unsignallable.add(4001)
    with pytest.raises(Stop, match="PID 4001 cannot be signalled"):
        closure.close(box_launch(box))
    assert box.signals == [] and set(box.alive) == {4000, 4001}


def test_recorded_child_is_stopped_after_parent_exits_and_reparents_it(tmp_path, monkeypatch):
    """Bug: a child escaped when its parent vanished after the descendant snapshot."""
    box = make_box(tmp_path, monkeypatch, ([CLAUDE], False, "reparent"))
    box.alive[4001] = ("python", str(box.wt), False)
    box.parents[4001] = 4000
    closure.close(box_launch(box))
    assert box.signals == [4001] and box.alive == {}


def test_permission_loss_after_preflight_is_a_controlled_partial_closure(tmp_path, monkeypatch):
    """Bug: signal permission loss escaped as a traceback after closure had begun."""
    box = make_box(tmp_path, monkeypatch, ([CLAUDE], False, "late-permission"))
    with pytest.raises(Stop, match="became unsignallable.*attempted and may be incomplete"):
        closure.close(box_launch(box))
    assert box.signals == [] and 4000 in box.alive


def test_terminate_waits_for_descendant_in_uninterruptible_wait(tmp_path, monkeypatch):
    """Bug: cleanup reported success while a SIGTERM-ignoring child in state U remained alive."""
    box = make_box(tmp_path, monkeypatch, ([CLAUDE], False, "uninterruptible-after-term"))
    launch = box_launch(box)
    owned = closure.Owned(4000, 0, "Mon Sep  7 10:00:00 2026 agent")
    with pytest.raises(Stop, match="PID 4000 did not stop"):
        closure._terminate(closure.Closure(launch), owned)
    assert box.signals == [4000] and 4000 in box.alive


def test_descendant_exits_during_identity_check(tmp_path, monkeypatch):
    """Bug: a child exiting during closure needlessly blocked redispatch after it was gone."""
    box = make_box(tmp_path, monkeypatch, ([CLAUDE], False, ""))
    observed = iter(["changed", None])
    monkeypatch.setattr(closure, "_signature", lambda _closure, _pid: next(observed))
    closure._terminate(
        closure.Closure(box_launch(box)),
        closure.Owned(4001, 1, "Mon Sep  7 10:00:00 2026 child"),
    )
    assert box.signals == []


def test_changed_descendant_still_present_refuses_signal(tmp_path, monkeypatch):
    """Bug: an identity retry could signal a PID now owned by another process."""
    box = make_box(tmp_path, monkeypatch, ([CLAUDE], False, ""))
    monkeypatch.setattr(closure, "_signature", lambda _closure, _pid: "changed")
    with pytest.raises(Stop, match="identity changed before termination"):
        closure._terminate(
            closure.Closure(box_launch(box)),
            closure.Owned(4001, 1, "Mon Sep  7 10:00:00 2026 child"),
        )
    assert box.signals == []


def test_handle_in_another_workspace_is_left_alone(tmp_path, monkeypatch):
    """Bug: a recorded handle now serving another workspace was closed with the predecessor."""
    box = make_box(tmp_path, monkeypatch, ([CLAUDE], True, ""))
    box.terminals["old-terminal"] = str(tmp_path / "elsewhere")
    closure.close(box_launch(box))
    assert box.events == ["term"] and "old-terminal" in box.terminals
    assert not (tmp_path / "state/example-client-old.orca").exists()


def test_unreachable_orca_keeps_the_handle_and_signals_nothing(tmp_path, monkeypatch):
    """Bug: the replacement overwrote the only record of a tab Orca could not check."""
    box = make_box(tmp_path, monkeypatch, ([CLAUDE], True, "orca-down"))
    with pytest.raises(Stop, match="predecessor closure was not attempted"):
        closure.close(box_launch(box))
    assert (
        box.signals == []
        and (tmp_path / "state/example-client-old.orca").read_text() == "old-terminal\n"
    )


def test_directory_session_handle_belongs_to_its_resolved_folder(tmp_path, monkeypatch):
    """Bug: a session root spelled through `..` missed the tab Orca lists under the real folder."""
    box = make_box(tmp_path, monkeypatch, ([CLAUDE], True, ""))
    box.terminals["old-terminal"] = str(box.wt)
    closure.close(
        Launch(
            "example-client", "example-client-old", "", claude_wt=box.wt, wt=tmp_path / "x/../wt"
        )
    )
    assert box.events == ["term", "close"] and "old-terminal" not in box.terminals


def test_tab_without_a_live_predecessor_is_left_open(tmp_path, monkeypatch):
    """Bug: a crashed session's tab, reused as a shell, was closed by the next redispatch."""
    box = make_box(tmp_path, monkeypatch, ([], True, ""))
    closure.close(box_launch(box))
    assert box.events == [] and "old-terminal" in box.terminals
    assert not (tmp_path / "state/example-client-old.orca").exists()


@pytest.mark.parametrize("changed", ["none", "pid", "birth", "absent"])
def test_self_shutdown_requires_the_caller_captured_before_detachment(
    tmp_path, monkeypatch, changed
):
    """A replacement must not inherit a prior worker's permission to stop itself."""
    box = make_box(tmp_path, monkeypatch, ([CLAUDE], True, ""))
    launch = box_launch(box)
    caller = closure.census(closure.Closure(launch))[0]
    if changed == "pid":
        caller = replace(caller, pid=3999)
    elif changed == "birth":
        caller = replace(caller, signature="earlier process")
    elif changed == "absent":
        box.alive.clear()
    if changed == "none":
        closure.close(launch, caller=caller)
        assert box.signals == [caller.pid]
    else:
        with pytest.raises(Stop, match="calling worker identity changed before shutdown"):
            closure.close(launch, caller=caller)
        assert box.signals == [] and "old-terminal" in box.terminals


def test_self_shutdown_failure_keeps_workspace_without_a_redispatch_retry(tmp_path, monkeypatch):
    """A harvest failure must not instruct its sender to start a replacement worker."""
    box = make_box(tmp_path, monkeypatch, ([CODEX], True, "close"))
    box.wt.mkdir()
    launch = box_launch(box)
    caller = closure.census(closure.Closure(launch))[0]
    with pytest.raises(Stop, match="old-terminal did not close") as refusal:
        closure.close(launch, caller=caller)
    assert "workspace kept" in refusal.value.text
    assert "inspect" in refusal.value.text and "--redispatch" not in refusal.value.text
    assert box.wt.is_dir() and "old-terminal" in box.terminals


def _stale_job(tmp_path, monkeypatch, fault):
    box = make_box(tmp_path, monkeypatch, ([CODEX], True, "close"))
    box.wt = tmp_path / "example-client-old"
    (box.wt / ".slopmeister-tmp").mkdir(mode=0o700, parents=True)
    monkeypatch.setenv("CODEX_THREAD_ID", str(uuid.uuid4()))
    box.alive[4000] = ("codex", str(box.wt), False)
    box.alive[4001] = ("sleep", str(box.wt), False)
    box.parents[4001] = 4000
    box.terminals.update({"old-terminal": str(box.wt), "global": ""})
    launch = replace(box_launch(box), redispatch=True, directory_requested=True, tool="codex")
    notes = box.wt / "example-client-old-NOTES.md"
    notes.write_text("Resume here.")
    tool = "claude" if fault == "tool" else "codex"
    identity = launch_identity.write(box.wt, (launch.name, tool, str(uuid.uuid4())))

    if fault == "notes":
        notes.unlink()
    if fault == "identity":
        identity.unlink()
    if fault == "scratch":
        (box.wt / ".slopmeister-tmp").rmdir()
    if fault == "second":
        box.terminals["new"] = str(box.wt)
    if fault == "path":
        monkeypatch.setattr(closure.worker_status_activity, "own_folder", lambda root: False)
    if fault == "abandon":
        launch = replace(launch, redispatch=False, abandon=True)
    return box, launch, notes


def _during_close(box, launch, fault):
    def close(handle, **kwargs):
        assert kwargs["timeout"] == 10
        box.close_terminal(handle, **kwargs)
        if fault == "worker":
            box.alive[5000] = ("codex", str(box.wt), False)
        if fault == "child":
            box.alive[4001] = ("sleep", str(box.wt), False)
        if fault == "census":
            box.fault = "ps"
        if fault == "inspect":
            box.fault = "stale-read"
        if fault == "record":
            launch.orca_file.write_text("replacement")
        if fault == "unknown":
            box.terminals["other"] = None
        if fault == "moved":
            box.terminals[handle] = "elsewhere"
        if fault == "resume":
            launch.resume = "existing"
        return fault != "unconfirmed"

    return close


@pytest.mark.parametrize(
    "fault",
    [
        "none",
        "unconfirmed",
        "worker",
        "child",
        "census",
        "inspect",
        "notes",
        "identity",
        "record",
        "moved",
        "unknown",
        "second",
        "scratch",
        "path",
        "abandon",
        "resume",
        "tool",
        "repository",
        "branch",
    ],
)
def test_stale_listing_rechecks_the_stopped_job_once(tmp_path, monkeypatch, capsys, fault):
    """Only the killed terminal may remain. A second stop could kill a new worker."""
    box, launch, notes = _stale_job(tmp_path, monkeypatch, fault)
    if fault in {"repository", "branch"}:
        launch.directory_requested = False

        def members(root):
            assert root == box.wt
            return [{"branch": "other" if fault == "branch" else launch.name}]

        monkeypatch.setattr(closure.repositories, "members", members)
    monkeypatch.setattr(closure.terminal, "close", _during_close(box, launch, fault))
    if fault in {"none", "repository"}:
        closure.close(launch)
        assert capsys.readouterr().out.count("retry") == 1
        assert not launch.orca_file.exists() and notes.read_text() == "Resume here."
    else:
        with pytest.raises(Stop, match="no replacement started") as refusal:
            closure.close(launch)
        if fault not in {"census", "inspect"}:
            expected = "close unconfirmed" if fault == "unconfirmed" else "close confirmed"
            assert f"({expected})" in refusal.value.text
        assert launch.orca_file.exists()
    assert box.events.count("close") == 1 and box.signals == [4001, 4000]
    assert "old-terminal" in box.terminals
