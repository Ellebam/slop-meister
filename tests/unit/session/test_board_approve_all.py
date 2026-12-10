"""Approve all approves each shown action once, and a single press still approves only its own."""

import io
import json
import os
from pathlib import Path
from types import SimpleNamespace

import pytest

from slopmeister.session import board
from slopmeister.session.decision_board import store as board_store
from tests.support.board import RUN, rows
from tests.unit.session import test_board_actions as single
from tests.unit.session.test_board_actions import (
    GITHUB,
    MERGE,
    PUSH,
    PUSH_COMMAND,
    QUESTION,
    pickup,
    press,
    shown,
)

# The same page, pinned devices and agent calls as the single-button tests.
config = single.config

MERGE_COMMAND = f"gh pr merge 7 --repo github.com/owner/repo --merge --match-head-commit {'a' * 40}"
SHOWN_PUSH = PUSH | {"text": ""}
SHOWN_MERGE = MERGE | {"text": ""}


def posted(monkeypatch, capsys, *listed):
    """Post through the delivered command, as a session does, and return the number."""
    question = json.dumps(QUESTION | {"actions": list(listed)}).encode()
    monkeypatch.setattr(board.sys, "stdin", SimpleNamespace(buffer=io.BytesIO(question)))
    assert board.main(["post", "--run", RUN]) == 0
    return json.loads(capsys.readouterr().out)["number"]


def test_tracer_approve_all_approves_each_shown_action_once(config, monkeypatch, tmp_path, capsys):
    number = posted(monkeypatch, capsys, PUSH, MERGE)
    question = shown(config, number)
    assert question["approve_all"] is True
    assert [action["kind"] for action in question["actions"]] == ["push", "merge"]
    assert press(config, number, action="all").status == 200
    code, printed = pickup(tmp_path, capsys, number, [SHOWN_PUSH, SHOWN_MERGE], "--once")
    assert code == 0 and printed == {
        "number": number,
        "approved": [
            {"action": 1} | SHOWN_PUSH | {"command": PUSH_COMMAND},
            {"action": 2} | SHOWN_MERGE | {"command": MERGE_COMMAND},
        ],
        "refused": [],
        "note": "",
    }
    again, nothing = pickup(tmp_path, capsys, number, [SHOWN_PUSH, SHOWN_MERGE], "--once")
    assert again == 1 and nothing is None


def comment(tmp_path, text="Merged after review."):
    body = tmp_path / "comment.md"
    body.write_text(text)
    body.chmod(0o600)
    return {"kind": "pr-comment", "target": GITHUB | {"body_file": str(body)}, "text": text}


def test_single_press_approves_only_its_own_action(config, monkeypatch, tmp_path, capsys):
    number = posted(monkeypatch, capsys, PUSH, MERGE)
    assert press(config, number, action="2").status == 200
    code, printed = pickup(tmp_path, capsys, number, [SHOWN_PUSH, SHOWN_MERGE], "--once")
    assert code == 0 and printed["refused"] == []
    assert printed["approved"] == [{"action": 2} | SHOWN_MERGE | {"command": MERGE_COMMAND}]


def test_failed_match_stops_only_its_own_action(config, monkeypatch, tmp_path, capsys):
    current = comment(tmp_path)
    number = posted(monkeypatch, capsys, PUSH, MERGE, current)
    assert press(config, number, action="all").status == 200
    stale = SHOWN_MERGE | {"target": SHOWN_MERGE["target"] | {"head": "c" * 40}}
    code, printed = pickup(tmp_path, capsys, number, [None, stale, current], "--once")
    assert code == 0 and [action["action"] for action in printed["approved"]] == [3]
    assert printed["refused"] == [
        {"action": 1, "reason": "the pressed action has no fresh read"},
        {"action": 2, "reason": "the pressed action differs from the fresh read"},
    ]


@pytest.mark.parametrize(
    "case",
    [
        (lambda body: body.write_text("Changed."), "the body file differs from the approved text"),
        (lambda body: body.unlink() or os.mkfifo(body, 0o600), "the body file could not be read"),
    ],
)
def test_changed_body_file_refuses_only_that_action(config, monkeypatch, tmp_path, capsys, case):
    """A named pipe must refuse its own action, not block the other approvals of the press."""
    change, reason = case
    current = comment(tmp_path)
    number = posted(monkeypatch, capsys, PUSH, current)
    assert press(config, number, action="all").status == 200
    change(Path(current["target"]["body_file"]))
    code, printed = pickup(tmp_path, capsys, number, [SHOWN_PUSH, current], "--once")
    assert code == 0 and [action["action"] for action in printed["approved"]] == [1]
    assert printed["refused"] == [{"action": 2, "reason": reason}]


def test_unverified_all_press_is_not_saved(config, monkeypatch, capsys):
    number = posted(monkeypatch, capsys, PUSH, MERGE)
    config["device"].id = "laptop"
    refused = press(config, number, action="all")
    assert (
        refused.status == 400 and "phone, Mac or local board" in json.loads(refused.text)["error"]
    )
    assert (
        board_store.read(Path(config["store"]), board_store.ReadRequest(RUN, number))["answer"]
        is None
    )


def test_one_action_or_an_older_client_question_offers_no_approve_all(config, monkeypatch, capsys):
    single = posted(monkeypatch, capsys, PUSH)
    older = board_store.post(
        Path(config["store"]), (RUN, ""), (QUESTION | {"actions": [PUSH, MERGE]}, "")
    )
    for number in (single, older):
        assert shown(config, number)["approve_all"] is False
        assert press(config, number, action="all").status == 400
        assert (
            board_store.read(Path(config["store"]), board_store.ReadRequest(RUN, number))["answer"]
            is None
        )


def test_wrong_expect_shape_keeps_the_press(config, monkeypatch, tmp_path, capsys):
    number = posted(monkeypatch, capsys, PUSH, MERGE)
    assert press(config, number, action="all").status == 200
    for wrong in (SHOWN_PUSH, [SHOWN_PUSH], [SHOWN_PUSH, SHOWN_MERGE, None], [SHOWN_PUSH, "push"]):
        assert pickup(tmp_path, capsys, number, wrong, "--once") == (1, None)
    assert (
        board.main(["pickup", "--board", "remote", "--run", RUN, "--number", str(number), "--once"])
        == 1
    )
    assert capsys.readouterr().out == ""
    code, printed = pickup(tmp_path, capsys, number, [SHOWN_PUSH, SHOWN_MERGE], "--once")
    assert code == 0 and len(printed["approved"]) == 2


def test_all_press_is_stored_so_an_older_board_approves_nothing(config, monkeypatch, capsys):
    number = posted(monkeypatch, capsys, PUSH, MERGE)
    assert press(config, number, action="all", note="Both.").status == 200
    row = next(row for row in rows(Path(config["store"])) if row["number"] == number)
    assert json.loads(row["answer"]) | {"source": None} == {
        "type": "action",
        "value": None,
        "note": "Both.",
        "all": True,
        "source": None,
    }
    stored = json.loads(row["details"])["actions"]
    assert [action["command"] for action in stored] == [PUSH_COMMAND, MERGE_COMMAND]


@pytest.mark.parametrize("flag", [False, "yes", True, "twice"])
def test_approve_all_needs_two_or_three_distinct_actions_and_true(config, flag):
    """One press must never approve the same command twice."""
    listed = {True: [PUSH], "twice": [PUSH, MERGE, PUSH]}.get(flag, [PUSH, MERGE])
    flag = True if flag == "twice" else flag
    with pytest.raises(board_store.Refused):
        board_store.post(
            Path(config["store"]),
            (RUN, ""),
            (QUESTION | {"actions": listed, "approve_all": flag}, ""),
        )
