"""An inbox wake alone identifies neither an operator nor the cause of an idle gap."""

import json
from pathlib import Path

import pytest

from slopmeister.threads.timing import claude, codex
from slopmeister.threads.timing.cli import main
from slopmeister.threads.timing.events import command_kind
from slopmeister.threads.timing.progress import timings
from slopmeister.threads.timing.report import summary
from tests.unit.threads.test_timing import (
    BASE,
    KICKOFF,
    REPORT,
    REVIEW,
    claude_log,
    codex_log,
    edited,
    ended,
    item,
    ran,
    rows,
    said,
    spent,
)

NOTICE = "You have 1 orchestration message. Run `orca orchestration check --run run_one`."
CHECK = "/opt/bin/orca orchestration check --terminal term_one --run run_one --json"
RELAY = "[board answer 2 relayed by manager group] Option A."
DIFF_REVIEW = "log=out\n" + REVIEW.replace("plan", "diff")


def inbox(body):
    return json.dumps({"ok": True, "result": {"messages": [{"body": body, "subject": "PRIVATE"}]}})


def test_unresolved_notice_keeps_its_seconds(tmp_path):
    claude_log(
        tmp_path, "one", [said(0, KICKOFF), *ended(10, 10), said(50, NOTICE), *ended(60, 10)]
    )
    measured = rows(tmp_path)[0]
    assert spent(measured, "wait_unknown") == 40
    assert spent(measured, "wait_operator") == 0
    assert sum(sum(stage.values()) for stage in measured["stages"].values()) == 60


def claude_history(tmp_path, messages, payloads):
    records = []
    for at, text in messages:
        records.append(said(at, text))
        if at in payloads:
            call, result = ran(at + 1, at + 2, CHECK)
            result["message"]["content"][0]["content"] = payloads[at]
            records.extend([call, result])
        if at == 20:
            records += edited(22, "src/app.py")
        records += ended(at + 10, 10)
    call, result, notice = ran(145, 200, DIFF_REVIEW, task="bg")
    records[-2:-2] = [call, result]
    records += [notice, *ended(210, 10)]
    claude_log(tmp_path, "worker", records)


def codex_history(tmp_path, messages, payloads):
    records = []
    for at, text in messages:
        records.append((at, item("UserMessage", content=[{"text": text}])))
        if at in payloads:
            records.append(
                (
                    at + 2,
                    item(
                        "CommandExecution",
                        command=[CHECK],
                        exit_code=0,
                        aggregated_output=payloads[at],
                    ),
                )
            )
        if at == 20:
            records.append((22, item("FileChange", changes={"src/app.py": {}})))
        records.append((at + 10, {"type": "task_complete", "duration_ms": 10000}))
    review = item("CommandExecution", command=[DIFF_REVIEW], exit_code=0)
    review.update(started_at_ms=(BASE + 145) * 1000, completed_at_ms=(BASE + 200) * 1000)
    records += [
        (200, review),
        (200, item("UserMessage", content=[{"text": NOTICE}])),
        (210, {"type": "task_complete", "duration_ms": 10000}),
    ]
    codex_log(tmp_path, {"id": "worker"}, records)


@pytest.mark.parametrize("history", [claude_history, codex_history])
def test_history_accounts_for_each_resumption_and_review(tmp_path, history, monkeypatch, capsys):
    # End each turn after ten seconds. The real review command spans the last idle gap.
    messages = [(0, KICKOFF), (20, "go"), (50, RELAY), (90, NOTICE), (140, NOTICE)]
    payloads = {90: inbox("Lab released."), 140: inbox("Status update only.")}
    history(tmp_path, messages, payloads)
    monkeypatch.setattr(Path, "home", lambda: tmp_path)
    assert main(["--since", "2026-01-01", "--host", "fixture"]) == 0
    measured = json.loads(capsys.readouterr().out)
    assert measured["entered"]["diff-review"] == BASE + 145
    assert measured["stages"]["implement"]["wait_operator"] == 20
    assert measured["idle_waits"]["direct"] == {"count": 1, "seconds": 10}
    assert measured["idle_waits"]["relayed"] == {"count": 1, "seconds": 20}
    assert spent(measured, "wait_event") == 30
    assert measured["idle_waits"]["event"] == {"count": 2, "seconds": 80}
    assert measured["idle_waits"]["unknown"] == {"count": 1, "seconds": 40}
    assert measured["stages"]["diff-review"]["wait_process"] >= 50
    assert sum(val["seconds"] for val in measured["idle_waits"].values()) == 150
    assert sum(sum(stage.values()) for stage in measured["stages"].values()) == 210
    assert "PRIVATE" not in json.dumps(measured)
    legacy = {k: v for k, v in measured.items() if k != "idle_waits"}
    assert "1 of 2 sessions" in summary([legacy, measured])


def test_a_review_mentioned_in_an_instruction_does_not_move_the_stage():
    assert command_kind(f"echo '{REVIEW}'") == "other"
    assert command_kind(f"echo 'notes; {REVIEW}'") == "other"
    for setup in ("log=out\n", "log=out; ", "cd /work && "):
        assert command_kind(setup + REVIEW.replace("plan", "diff")) == "review-diff"


@pytest.mark.parametrize("tool", ["claude", "codex"])
def test_inbox_plan_answer_resumes_live_progress(tmp_path, tool):
    check = (
        '"$orca_cli" orchestration check --terminal "$ORCA_TERMINAL_HANDLE" --run run_one --json'
    )
    if tool == "claude":
        call, result = ran(31, 32, check)
        result["message"]["content"][0]["content"] = inbox(RELAY)
        claude_log(
            tmp_path,
            "worker",
            [
                said(0, KICKOFF),
                *ended(10, 10, REPORT),
                said(30, NOTICE),
                call,
                result,
                *edited(40, "src/app.py"),
            ],
        )
        session = claude.read(str(next(tmp_path.rglob("worker.jsonl"))))
    else:
        events = [
            (0, item("UserMessage", content=[{"text": KICKOFF}])),
            (9, item("AgentMessage", content=[{"text": REPORT}])),
            (10, {"type": "task_complete"}),
            (30, item("UserMessage", content=[{"text": NOTICE}])),
            (
                32,
                item(
                    "CommandExecution", command=[check], aggregated_output=inbox(RELAY), exit_code=0
                ),
            ),
            (40, item("FileChange", changes={"src/app.py": {}})),
        ]
        session, _ = codex.read(str(codex_log(tmp_path, {"id": "worker"}, events)), starts=True)
    live = timings(session, BASE + 50)
    assert (live["stage"], live["extra_rounds"]) == ("implement", 1)


@pytest.mark.parametrize(
    ("command", "output"),
    [
        (CHECK.replace("run_one", "run_two"), inbox(RELAY)),
        (CHECK.replace("--json", "--environment elsewhere --json"), inbox(RELAY)),
        (CHECK, "truncated " + inbox(RELAY)),
        (CHECK, json.dumps({"ok": True, "result": {"messages": [{"body": RELAY}, {}]}})),
        (CHECK, inbox("The log said: " + RELAY)),
        (CHECK, inbox("Lab release pending.")),
    ],
)
def test_inconclusive_inbox_reads_stay_unknown(tmp_path, command, output):
    call, result = ran(31, 32, command)
    result["message"]["content"][0]["content"] = output
    claude_log(tmp_path, "one", [said(0, KICKOFF), *ended(10, 10), said(30, NOTICE), call, result])
    assert rows(tmp_path)[0]["idle_waits"]["unknown"] == {"count": 1, "seconds": 20}
