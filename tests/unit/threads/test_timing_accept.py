"""The acceptance wait ends at the merge or clean-up, whoever ordered it, and counts while open."""

import json
from pathlib import Path
import time

import pytest

from slopmeister.threads.timing import history
from slopmeister.threads.timing.cli import main
from slopmeister.threads.timing.events import Session, command_kind
from tests.unit.threads.test_timing import (
    BASE,
    KICKOFF,
    REPORT,
    REVIEW,
    claude_log,
    edited,
    ended,
    ran,
    rows,
    said,
    saved_run,
    stamp,
)

RELAYED = "[board answer 5 relayed by manager bot:Lead] Choice: accept and merge."
REMOVE = (
    "cd /work && /opt/slopmeister/bin/slopmeister workspace-remove --self -- /work/x <<'R'\nok\nR"
)


MAILED = "orca orchestration send --to bot:Lead --type status --subject 'CI green abc123' --body x"


def delivered(handoff: str = "CI green abc123", cwd: str | None = None) -> list[dict]:
    """A spine session through tester and diff review whose handoff the log does not mark."""
    first = said(0, KICKOFF, cwd) if cwd else said(0, KICKOFF)
    records = [first, *ended(60, 60), said(120, "go"), *ran(130, 190, REVIEW)]
    records += [*edited(200, "/work/src/a.py"), *ran(510, 570, REVIEW.replace("plan", "diff"))]
    return [*records, *ended(600, 90, handoff)]


@pytest.mark.parametrize(
    ("command", "kind"),
    [
        ("/opt/slopmeister/bin/slopmeister workspace-remove --self -- /work/x", "cleanup"),
        (REMOVE, "cleanup"),
        ("task --dir /opt/slopmeister workspace:remove -- /work/x", "cleanup"),
        ("task workspace:remove -- /work/x", "cleanup"),
        ("bin/slopmeister workspace-remove --self --stop-only -- /work/x", "harvest-stop"),
        ("task --dir /opt/slopmeister workspace:remove -- --stop-only /work/x", "harvest-stop"),
        ("rg -n 'workspace-remove --self --stop-only' dist/", "other"),
        ("rg -n 'workspace-remove --self' dist/", "other"),
        ('git commit -m "Run workspace-remove at harvest"', "commit"),
        ("cd /work/x && gh pr merge 5 --squash", "pr-merge"),
        ("printf 'Next step: gh pr merge 5'", "other"),
        ("printf 'Next step; gh pr merge 5'", "other"),
        ('grep -n "squash\\|gh pr merge\\|argv" tests/x.py', "other"),
        ("gh pr merge --help", "other"),
        ('if ok; then\n  gh pr merge "$n" --repo "x" \\\n    --squash\nfi', "pr-merge"),
        ("n=5 bash -c '\n(\n  awk '\"'\"'/x/'\"'\"' f\n  gh pr merge 5\n)'", "pr-merge"),
    ],
)
def test_only_a_run_clean_up_is_an_end_marker(command, kind):
    assert command_kind(command) == kind


def test_a_bot_relayed_acceptance_ends_at_the_merge(tmp_path):
    """Escaping bug: a relayed acceptance and the worker's merge left the wait without an end."""
    records = [*delivered(), said(4000, RELAYED), *ran(4010, 4020, "gh pr merge 5 --squash")]
    claude_log(tmp_path, "one", [*records, *ran(4030, 4040, REMOVE), *ended(4050, 50)])
    saved_run(tmp_path, 300, "claude", "pass")
    measured = rows(tmp_path)[0]
    assert measured["entered"]["accept"] == BASE + 600
    assert measured["entered"]["finalize"] == BASE + 4010
    assert measured["stages"]["accept"]["wait_operator"] == 3400


def test_a_paused_session_stays_at_acceptance_and_a_failed_merge_ends_nothing(tmp_path):
    records = [*delivered(), said(4000, RELAYED), *ran(4010, 4020, "gh pr merge 5 --squash")]
    records[-1]["message"]["content"][0]["is_error"] = True
    stop = REMOVE.replace("--self", "--self --stop-only")
    claude_log(tmp_path, "one", [*records, *ran(4030, 4040, stop), *ended(4050, 50)])
    saved_run(tmp_path, 300, "claude", "pass")
    measured = rows(tmp_path)[0]
    assert measured["entered"]["tester"] == BASE + 300
    assert "accept" not in measured["entered"]
    assert "finalize" not in measured["entered"]


def test_a_stopped_harvest_ends_the_wait_only_at_acceptance(tmp_path):
    """Escaping bug: a bot merged elsewhere and the stopped harvest left the wait without an end."""
    stop = REMOVE.replace("--self", "--self --stop-only")
    records = [*delivered(REPORT), said(4000, "Brief: finish the task."), *ran(4030, 4040, stop)]
    claude_log(tmp_path, "one", [*records, *ended(4050, 50)])
    saved_run(tmp_path, 300, "claude", "pass")
    measured = rows(tmp_path)[0]
    assert measured["entered"]["accept"] == BASE + 600
    assert measured["entered"]["finalize"] == BASE + 4030
    assert measured["stages"]["accept"]["wait_operator"] == 3400


def test_a_merge_without_an_acceptance_stage_adds_no_wait(tmp_path):
    """Wrong input: a session that never reached the tester stage gets no acceptance."""
    records = [said(0, KICKOFF), *ended(60, 60), said(120, "go"), *edited(200, "/work/src/a.py")]
    records += [*ended(300, 100), said(4000, RELAYED), *ran(4010, 4020, "gh pr merge 5")]
    claude_log(tmp_path, "one", [*records, *ran(4030, 4040, REMOVE), *ended(4050, 50)])
    measured = rows(tmp_path)[0]
    assert measured["entered"]["implement"] == BASE + 200
    assert "accept" not in measured["entered"]
    assert "finalize" not in measured["entered"]
    assert "accept" not in measured["stages"]


def test_an_unmarked_wake_up_at_acceptance_is_still_the_operator_wait(tmp_path):
    """Escaping bug: a bot mail outside the relay form booked the acceptance wait as unknown."""
    notice = "You have 1 orchestration message. Run `orca orchestration check --run run_one`."
    records = [*delivered(REPORT), said(4000, notice), *ran(4010, 4020, "gh pr merge 5")]
    claude_log(tmp_path, "one", [*records, *ended(4050, 50)])
    saved_run(tmp_path, 300, "claude", "pass")
    measured = rows(tmp_path)[0]
    assert measured["entered"]["accept"] == BASE + 600
    assert measured["stages"]["accept"] == {"wait_operator": 3400, "model": 10}


def test_a_redispatched_task_is_one_row_with_its_end(tmp_path):
    """Escaping bug: the fragment at acceptance stayed open, a freeform redispatch was dropped."""
    claude_log(tmp_path, "first", delivered(REPORT))
    saved_run(tmp_path, 300, "claude", "pass")
    redispatch = KICKOFF.replace("spine", "freeform")
    later = [said(4000, redispatch), *ran(4010, 4020, "gh pr merge 5"), *ended(4050, 50)]
    claude_log(tmp_path, "second", later)
    [measured] = rows(tmp_path)
    assert measured["tester_runs"] == ["pass"]
    assert measured["counts"]["source_files"] == 1
    assert measured["entered"]["finalize"] == BASE + 4010
    assert measured["stages"]["accept"]["wait_operator"] == 3400


def test_a_reused_worktree_gives_one_row_per_spine_task(tmp_path):
    claude_log(tmp_path, "first", [*delivered(REPORT), *ran(700, 710, "gh pr merge 5")])
    saved_run(tmp_path, 300, "claude", "pass")
    claude_log(tmp_path, "aside", [said(1000, "Mode: freeform"), *ended(1060, 60)])
    claude_log(tmp_path, "second", [said(5000, KICKOFF), *ended(5060, 60)])
    claude_log(tmp_path, "freeform", [said(6000, "Mode: freeform"), *ended(6060, 60)])
    first, second = rows(tmp_path)
    assert first["entered"]["finalize"] == BASE + 700
    assert second["start"] == round(BASE + 5000)
    assert "finalize" not in second["entered"]


def test_a_wait_still_open_counts_up_to_the_measurement(tmp_path, monkeypatch, capsys):
    """Escaping bug: a session waiting for acceptance at measurement time added no wait."""
    monkeypatch.setattr(Path, "home", lambda: tmp_path)
    present = tmp_path / "work/slopmeister-2-open"
    present.mkdir(parents=True)
    tested = [*ran(300, 310, "bin/slopmeister tester launch")]
    claude_log(tmp_path, "open", [*delivered(REPORT, str(present)), *tested])
    claude_log(tmp_path, "gone", [*delivered(REPORT, str(tmp_path / "removed")), *tested])
    mailed = tmp_path / "work/slopmeister-3-mailed"
    mailed.mkdir(parents=True)
    claude_log(tmp_path, "mailed", [*delivered(cwd=str(mailed)), *tested, *ran(620, 625, MAILED)])
    before = time.time()
    assert main(["--since", stamp(0)]) == 0
    after = time.time()
    found = {row["session"]: row for row in map(json.loads, capsys.readouterr().out.splitlines())}
    waiting, gone = found["open"], found["gone"]
    assert waiting["accept_open"] is True
    assert "finalize" not in waiting["entered"]
    open_wait = waiting["stages"]["accept"]["wait_operator"]
    assert before - waiting["end"] - 1 <= open_wait <= after - waiting["end"] + 1
    assert "accept_open" not in gone
    assert found["mailed"]["accept_open"] is True
    assert found["mailed"]["stages"]["accept"]["wait_operator"] > 0
    assert gone["entered"]["accept"] == BASE + 600
    assert "wait_operator" not in gone["stages"].get("accept", {})


def test_an_order_with_no_turn_end_after_the_diff_review_adds_no_wait(tmp_path):
    """Stage changes stay in time order when the last turn end lies before the diff review."""
    records = [said(0, KICKOFF), *ended(60, 60), said(120, "go"), *ran(130, 190, REVIEW)]
    records += [*edited(200, "/work/src/a.py"), *ran(510, 570, REVIEW.replace("plan", "diff"))]
    claude_log(tmp_path, "one", [*records, said(4000, RELAYED), *ran(4010, 4020, "gh pr merge 5")])
    saved_run(tmp_path, 300, "claude", "pass")
    entered = rows(tmp_path)[0]["entered"]
    assert entered["diff-review"] == BASE + 510
    assert entered["accept"] == entered["finalize"] == BASE + 4010


def test_merge_keeps_every_total_of_its_fragments():
    """Escaping bug: a merged task lost the approvals, tester runs and totals of its fragments."""
    first = Session("codex", activity=[1.0], approvals=[(1.0, 2.0)], tester_runs=["fail"])
    first.sources, first.compactions, first.cost_usd, first.lines = {"/a"}, 1, 0.5, 10
    second = Session("codex", activity=[5.0], approvals=[(5.0, 6.0)], tester_runs=["pass"])
    second.sources, second.compactions, second.cost_usd, second.lines = {"/b"}, 2, 1.5, 20
    merged = history.merge([second, first])
    assert merged.approvals == [(1.0, 2.0), (5.0, 6.0)]
    assert merged.tester_runs == ["fail", "pass"]
    assert merged.sources == {"/a", "/b"}
    assert (merged.compactions, merged.cost_usd, merged.lines) == (3, 2.0, 30)
