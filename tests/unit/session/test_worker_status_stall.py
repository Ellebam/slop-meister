"""Two wakes per stall, through a nudge and an escalation, and when a stall starts again."""

import json
from unittest import mock

import pytest

from slopmeister.session import launch_identity
from slopmeister.session import worker_status_progress as monitor
from slopmeister.session import worker_status_read as status
from slopmeister.session import worker_status_watch as watch
from tests.unit.session.test_worker_status import NOW, A, observation


def test_stall_window_restarts_when_a_wait_clears_while_working(monkeypatch):
    now = NOW
    monkeypatch.setattr(status, "now_ms", lambda: now)
    progress = monitor.Progress()
    old = observation(A, work=NOW - 10 * monitor.STALL)
    assert progress.due(A, old | {"wait": "interactive"}) is None
    now += monitor.INTERVAL
    assert progress.due(A, old) == (now + monitor.STALL, "nudge")
    assert progress.due(A, old) == (now + monitor.STALL, "nudge")


def test_stall_window_restarts_after_an_unverified_identity(monkeypatch):
    now = NOW
    monkeypatch.setattr(status, "now_ms", lambda: now)
    progress = monitor.Progress()
    old = observation(A, work=NOW - 10 * monitor.STALL)
    assert progress.due(A, old) == (now, "nudge")
    assert progress.due(A, None) is None
    now += monitor.INTERVAL
    assert progress.due(A, old) == (now + monitor.STALL, "nudge")


def test_returning_worker_starts_a_fresh_stall(monkeypatch):
    now = NOW
    monkeypatch.setattr(status, "now_ms", lambda: now)
    nudged = monitor.Worker(A.host, A.workspace, A.session, NOW - monitor.ESCALATE, A.since)
    monkeypatch.setattr(status, "observe", lambda *_: ([observation(A)], None))
    progress = {}
    assert [item["review"] for item in monitor.sample("orca", [nudged], progress)[0]] == [
        "escalate"
    ]
    now += monitor.INTERVAL
    assert monitor.sample("orca", [], progress) == ([], now + monitor.INTERVAL)
    now += monitor.INTERVAL
    assert monitor.sample("orca", [nudged], progress)[0] == []
    assert progress[A.key].stall(nudged) == (now + monitor.STALL, "nudge")


def test_a_stall_after_a_verified_wait_starts_with_a_nudge(monkeypatch):
    """Bug: the nudge of a stall that a verified wait ended makes the next stall escalate first."""
    now = NOW
    monkeypatch.setattr(status, "now_ms", lambda: now)
    nudged = monitor.Worker(A.host, A.workspace, A.session, NOW - monitor.ESCALATE, A.since)
    progress = monitor.Progress()
    row = observation(A, work=NOW - 2 * monitor.ESCALATE)
    assert progress.due(nudged, row) == (NOW, "escalate")
    assert progress.due(nudged, row | {"wait": "interactive"}) is None
    now += monitor.INTERVAL
    assert progress.due(nudged, row) == (now + monitor.STALL, "nudge")


def test_the_last_wake_escalates_before_the_roster_shows_the_nudge(monkeypatch):
    """Bug: the bot has not saved its nudge time yet, so the last wake of a stall nudges again,
    a notes write postponed the escalation, and a notes write then reopened the escalated stall."""
    now = NOW
    monkeypatch.setattr(status, "now_ms", lambda: now)
    row = observation(A, work=NOW - 1)
    monkeypatch.setattr(status, "observe", lambda *_: ([row], None))
    progress = {}

    def wake():
        due, _ = monitor.sample("orca", [A], progress)
        for item in due:
            progress[A.key].record_notice(now, item["review"])
        return [item["review"] for item in due]

    assert wake() == []
    now += monitor.STALL
    assert wake() == ["nudge"]
    now += monitor.STALL - 1
    row["notesAt"] = now
    now += 1
    assert wake() == ["escalate"]
    row["notesAt"] = now
    for _ in range(3):
        now += monitor.STALL
        assert wake() == []


def test_an_unread_gap_restarts_the_window_before_the_unshown_nudge_escalates(monkeypatch):
    """Bug: a worker that was unreadable past the escalation deadline escalated on its first
    sample back, although its stall window restarts when it returns."""
    now = NOW
    monkeypatch.setattr(status, "now_ms", lambda: now)
    rows = [observation(A, work=NOW - 1)]
    monkeypatch.setattr(status, "observe", lambda *_: (rows, None))
    progress = {}

    def wake():
        due, _ = monitor.sample("orca", [A], progress)
        for item in due:
            progress[A.key].record_notice(now, item["review"])
        return [item["review"] for item in due]

    now += monitor.STALL
    assert wake() == ["nudge"]
    shown, rows[:] = rows[0], []
    now += monitor.ESCALATE + 1
    assert wake() == []
    rows[:] = [shown]
    assert wake() == []
    now += monitor.STALL - 1
    assert wake() == []
    now += 1
    assert wake() == ["escalate"]


def test_bot_gets_two_wakes_per_stall_through_nudge_and_escalation(monkeypatch):
    now = NOW
    monkeypatch.setattr(status, "now_ms", lambda: now)
    row = observation(A, work=NOW - monitor.STALL)
    monkeypatch.setattr(status, "observe", lambda *_: ([row], None))
    progress = {}
    worker = A

    def wake():
        due, _ = monitor.sample("orca", [worker], progress)
        for item in due:
            progress[A.key].record_notice(now, item["review"])
        return [item["review"] for item in due]

    assert wake() == ["nudge"]
    # The bot nudges two minutes later and refreshes the roster with the nudge time.
    worker = monitor.Worker(A.host, A.workspace, A.session, now + 2 * monitor.MINUTE, A.since)
    now += 6 * monitor.MINUTE
    assert wake() == []
    # Its last wake waits for the escalation deadline, not only for 15 minutes after the first.
    now += monitor.STALL - 6 * monitor.MINUTE
    assert wake() == []
    now += 2 * monitor.MINUTE
    assert wake() == ["escalate"]
    for _ in range(4):
        now += monitor.STALL
        assert wake() == []
    row["workAt"] = now
    now += monitor.STALL
    assert wake() == ["nudge"]


def test_failed_read_does_not_reopen_an_escalated_stall(monkeypatch):
    """Bug: one failed Orca read between two identical reads wakes the bot for the same stall."""
    now = NOW
    monkeypatch.setattr(status, "now_ms", lambda: now)
    row = observation(A, work=NOW - monitor.STALL)
    monkeypatch.setattr(status, "observe", lambda *_: ([row], None))
    progress = {}
    worker = A

    def wake():
        due, _ = monitor.sample("orca", [worker], progress)
        for item in due:
            progress[A.key].record_notice(now, item["review"])
        return [item["review"] for item in due]

    assert wake() == ["nudge"]
    worker = monitor.Worker(A.host, A.workspace, A.session, now, A.since)
    now += monitor.ESCALATE
    assert wake() == ["escalate"]
    monkeypatch.setattr(status, "observe", mock.Mock(side_effect=status.ReadError("no answer")))
    now += monitor.INTERVAL
    assert wake() == []
    monkeypatch.setattr(status, "observe", lambda *_: ([row], None))
    for _ in range(4):
        now += monitor.STALL
        assert wake() == []


def test_a_rearmed_watcher_escalates_an_unresolved_nudge_only_once(monkeypatch):
    """Bug: a watcher re-armed with an unresolved nudge counts its escalation as the first of two
    wakes, so the same stall escalates again 15 minutes later."""
    now = NOW
    monkeypatch.setattr(status, "now_ms", lambda: now)
    row = observation(A, work=NOW - 2 * monitor.STALL)
    monkeypatch.setattr(status, "observe", lambda *_: ([row], None))
    worker = monitor.Worker(A.host, A.workspace, A.session, NOW - monitor.STALL, A.since)
    progress = {}

    def wake():
        due, _ = monitor.sample("orca", [worker], progress)
        for item in due:
            progress[A.key].record_notice(now, item["review"])
        return [item["review"] for item in due]

    assert wake() == ["escalate"]
    for _ in range(4):
        now += monitor.STALL
        assert wake() == []


def test_a_worker_that_rejoins_after_an_unread_row_starts_a_fresh_stall(monkeypatch):
    """Bug: an unread row before a roster removal made the returning worker continue its old
    escalated stall while another worker kept the timer running, so it never got a nudge."""
    now = NOW
    monkeypatch.setattr(status, "now_ms", lambda: now)
    other = monitor.Worker(A.host, "/opt/task-b", "b", 0, NOW)
    worker = monitor.Worker(A.host, A.workspace, A.session, NOW - monitor.ESCALATE, A.since)
    rows = [observation(A, work=NOW - 2 * monitor.STALL), observation(other, work=NOW)]
    monkeypatch.setattr(status, "observe", lambda *_: (rows, None))
    progress = {}

    def wake(workers):
        due, _ = monitor.sample("orca", workers, progress)
        for item in due:
            key = (item["host"], item["workspace"], item["orcaSessionId"])
            progress[key].record_notice(now, item["review"])
        return [item["review"] for item in due if item["workspace"] == A.workspace]

    assert wake([worker, other]) == ["escalate"]
    rows = rows[1:]
    now += monitor.INTERVAL
    assert wake([worker, other]) == []
    now += monitor.INTERVAL
    assert wake([other]) == []
    rows = [observation(A, work=NOW - 2 * monitor.STALL), *rows]
    now += monitor.INTERVAL
    assert wake([worker, other]) == []
    now += monitor.STALL
    assert wake([worker, other]) == ["nudge"]


def _timer(tmp_path, monkeypatch, worker):
    """One timer pass for a roster of one worker, its wakes saved as the real timer saves them."""
    owner = watch.Owner(str(tmp_path), "chat", "bot:Lead")
    config = watch.roster({}, owner, [worker])
    launch_identity.replace_bytes(tmp_path / "roster.json", json.dumps(config).encode(), mode=0o600)
    monkeypatch.setattr(watch.Owner, "current", lambda *_: True)
    monkeypatch.setattr(watch, "notify", lambda *_: None)

    def wake(progress):
        due, _ = monitor.sample("orca", [worker], progress)
        watch.send_current("orca", tmp_path, config, due, progress)
        return [item["review"] for item in due]

    return wake


@pytest.mark.parametrize("failed", [False, True], ids=["saved", "save_failed"])
def test_a_restarted_timer_does_not_escalate_a_delivered_stall_again(tmp_path, monkeypatch, failed):
    """Bug: a timer restarted after the escalation reminder lost its count and escalated the
    same unresolved nudge a third time, also when the first save of that count failed."""
    now = NOW
    monkeypatch.setattr(status, "now_ms", lambda: now)
    work = [NOW - 2 * monitor.STALL]
    monkeypatch.setattr(status, "observe", lambda *_: ([observation(A, work=work[0])], None))
    worker = monitor.Worker(A.host, A.workspace, A.session, NOW - monitor.STALL, A.since)
    wake = _timer(tmp_path, monkeypatch, worker)

    progress, save = {}, watch.keep_stalls
    with mock.patch.object(watch, "keep_stalls", side_effect=OSError if failed else save):
        assert wake(progress) == ["escalate"]
    now += monitor.INTERVAL
    assert wake(progress) == []
    now += monitor.STALL
    assert wake(watch.carried(tmp_path)) == []
    work[0] = now
    now += monitor.STALL
    assert wake(watch.carried(tmp_path)) == ["nudge"]


def test_a_restarted_timer_does_not_repeat_a_delivered_nudge(tmp_path, monkeypatch):
    """Bug: a timer restarted before the roster showed the nudge time sent the same nudge again."""
    now = NOW
    monkeypatch.setattr(status, "now_ms", lambda: now)
    rows = [observation(A, work=NOW - 2 * monitor.STALL)]
    monkeypatch.setattr(status, "observe", lambda *_: (rows, None))
    worker = monitor.Worker(A.host, A.workspace, A.session, 0, A.since)
    wake = _timer(tmp_path, monkeypatch, worker)

    assert wake({}) == ["nudge"]
    now += monitor.INTERVAL
    assert wake(watch.carried(tmp_path)) == []
    now += monitor.STALL
    assert wake(watch.carried(tmp_path)) == ["escalate"]
    now += monitor.STALL
    assert wake(watch.carried(tmp_path)) == []


@pytest.mark.parametrize("restart", ["never", "wait", "resumption"])
def test_a_restart_after_a_resumption_still_nudges_the_fresh_stall(tmp_path, monkeypatch, restart):
    """Bug: a timer restarted during a verified wait, or after the resumption that followed it,
    brought back the old stall's escalation and stayed silent for the fresh stall."""
    now = NOW
    monkeypatch.setattr(status, "now_ms", lambda: now)
    rows = [observation(A, work=NOW - 2 * monitor.STALL)]
    monkeypatch.setattr(status, "observe", lambda *_: (rows, None))
    worker = monitor.Worker(A.host, A.workspace, A.session, NOW - monitor.STALL, A.since)
    timer, progress = _timer(tmp_path, monkeypatch, worker), {}

    def wake():
        return timer(progress)

    assert wake() == ["escalate"]
    rows[0] = rows[0] | {"wait": "interactive"}
    now += monitor.INTERVAL
    assert wake() == []
    if restart == "wait":
        progress = watch.carried(tmp_path)
    rows[0] = rows[0] | {"wait": None}
    now += monitor.INTERVAL
    assert wake() == []
    if restart == "resumption":
        progress = watch.carried(tmp_path)
    now += monitor.STALL
    assert wake() == ["nudge"]


def test_a_worker_readded_between_two_samples_starts_a_fresh_stall(monkeypatch):
    """Bug: a removal and a return between two timer samples left the old escalated stall in the
    timer's memory, so the returning worker got no nudge in any later stall window."""
    now = NOW
    monkeypatch.setattr(status, "now_ms", lambda: now)
    other = monitor.Worker(A.host, "/opt/task-b", "b", 0, NOW)
    worker = monitor.Worker(A.host, A.workspace, A.session, NOW - monitor.ESCALATE, A.since)
    rows = [observation(A, work=NOW - 2 * monitor.STALL), observation(other, work=NOW)]
    monkeypatch.setattr(status, "observe", lambda *_: (rows, None))
    progress = {}

    def wake(workers):
        due, _ = monitor.sample("orca", workers, progress)
        for item in due:
            key = (item["host"], item["workspace"], item["orcaSessionId"])
            progress[key].record_notice(now, item["review"])
        return [item["review"] for item in due if item["workspace"] == A.workspace]

    assert wake([worker, other]) == ["escalate"]
    now += monitor.INTERVAL
    # The roster dropped the worker and added it back before this sample, with a new start.
    returned = monitor.Worker(A.host, A.workspace, A.session, 0, now)
    assert wake([returned, other]) == ["nudge"]


def test_a_restarted_timer_restores_the_whole_stall_state(tmp_path):
    """Bug: a restart lost a verified wait or an unread sample, so the timer's next notice differed
    from the notice of a timer that kept running."""
    stall = monitor.Progress(
        latest=5,
        work=6,
        response="done",
        quiet=1,
        notices=1,
        last_notice=2,
        resumed=3,
        restart=4,
        eligible=False,
        unread=True,
        since=7,
    )
    watch.keep_stalls(tmp_path, {A.key: watch.record(stall)})
    assert watch.carried(tmp_path)[A.key] == stall


@pytest.mark.parametrize("restarted", [False, True])
def test_a_restarted_timer_keeps_work_it_observed(tmp_path, monkeypatch, restarted):
    """Bug: a file the worker wrote and then removed was lost with a restart, so the restarted
    timer nudged two minutes after verified work."""
    now = NOW
    monkeypatch.setattr(status, "now_ms", lambda: now)
    work = [NOW]
    monkeypatch.setattr(status, "observe", lambda *_: ([observation(A, work=work[0])], None))
    worker = monitor.Worker(A.host, A.workspace, A.session, 0, A.since)
    wake = _timer(tmp_path, monkeypatch, worker)
    progress = {}

    assert wake(progress) == []
    work[0], now = NOW - 2 * monitor.STALL, now + monitor.INTERVAL
    assert wake(watch.carried(tmp_path) if restarted else progress) == []


@pytest.mark.parametrize(
    ("evidence", "woken"), [("moved", []), ("failed", []), ("idle", ["escalate"])]
)
def test_a_failed_activity_read_is_unread_not_idle(monkeypatch, evidence, woken):
    """Bug: a worker that edited a tracked file after its nudge escalated when only the separate
    activity read failed, as if it had done nothing."""
    monkeypatch.setattr(status, "now_ms", lambda: NOW)
    agent = {"state": "working", "agentWait": None, "hasLivePty": True, "orcaSessionId": A.session}
    worktrees = [{"path": A.workspace, "agents": [agent]}]
    payload = {"ok": True, "result": {"truncated": False, "worktrees": worktrees}}
    monkeypatch.setattr(status, "read_json", lambda _command: payload)
    stamps = {"moved": {"workAt": NOW - monitor.MINUTE}, "failed": None, "idle": {}}[evidence]
    whole = {"notesAt": None, "workAt": None, "removed": "0" * 64}
    found = {} if stamps is None else {A.workspace: whole | stamps}
    monkeypatch.setattr(status, "activity", lambda _host, _paths: found)
    nudged = monitor.Worker(A.host, A.workspace, A.session, NOW - monitor.ESCALATE, A.since)
    assert [item["review"] for item in monitor.sample("orca", [nudged], {})[0]] == woken
