"""Approve all approves each shown action once, and a single press still approves only its own."""

import io
import json
import os
from pathlib import Path
from types import SimpleNamespace

import pytest

from slopmeister.session import board, board_actions, board_service, board_store, board_web
from tests.support.board import OPERATOR, RUN, page
from tests.unit.session import test_board_actions as single
from tests.unit.session.test_board_actions import (
    COMMIT_TARGET,
    GITHUB,
    GITLAB_UPDATE,
    MERGE,
    PUSH,
    PUSH_COMMAND,
    QUESTION,
    REMOTE,
    pickup,
    press,
)

# The same page, pinned devices and agent calls as the single-button tests.
config = single.config

MERGE_COMMAND = f"gh pr merge 7 --repo github.com/owner/repo --merge --match-head-commit {'a' * 40}"
SHOWN_PUSH = PUSH | {"text": ""}
SHOWN_MERGE = MERGE | {"text": ""}
VIEW = {board_service.LOGIN_HEADER: OPERATOR, "X-Forwarded-For": "192.0.2.3"}


def posted(monkeypatch, capsys, *listed):
    """Post through the delivered command, as a session does, and return the number."""
    question = json.dumps(QUESTION | {"actions": list(listed)}).encode()
    monkeypatch.setattr(board.sys, "stdin", SimpleNamespace(buffer=io.BytesIO(question)))
    assert board.main(["post", "--run", RUN]) == 0
    return json.loads(capsys.readouterr().out)["number"]


def test_tracer_approve_all_approves_each_shown_action_once(config, monkeypatch, tmp_path, capsys):
    number = posted(monkeypatch, capsys, PUSH, MERGE)
    shown = page(config, "GET", "/", VIEW).text
    assert "Approve all 2 actions" in shown
    assert "Approve only push 1" in shown and "Approve only merge 2" in shown
    assert press(config, number, action="all").status == 303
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
    assert press(config, number, action="2").status == 303
    code, printed = pickup(tmp_path, capsys, number, [SHOWN_PUSH, SHOWN_MERGE], "--once")
    assert code == 0 and printed["refused"] == []
    assert printed["approved"] == [{"action": 2} | SHOWN_MERGE | {"command": MERGE_COMMAND}]


def test_failed_match_stops_only_its_own_action(config, monkeypatch, tmp_path, capsys):
    current = comment(tmp_path)
    number = posted(monkeypatch, capsys, PUSH, MERGE, current)
    assert press(config, number, action="all").status == 303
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
    assert press(config, number, action="all").status == 303
    change(Path(current["target"]["body_file"]))
    code, printed = pickup(tmp_path, capsys, number, [SHOWN_PUSH, current], "--once")
    assert code == 0 and [action["action"] for action in printed["approved"]] == [1]
    assert printed["refused"] == [{"action": 2, "reason": reason}]


def test_unverified_all_press_is_not_saved(config, monkeypatch, capsys):
    number = posted(monkeypatch, capsys, PUSH, MERGE)
    config["device"].id = "laptop"
    refused = press(config, number, action="all")
    assert refused.status == 400 and "was not saved" in refused.text
    assert board_store.read(Path(config["store"]), (RUN, ""), number)["answer"] is None


def test_one_action_or_an_older_client_question_offers_no_approve_all(config, monkeypatch, capsys):
    single = posted(monkeypatch, capsys, PUSH)
    older = board_store.post(
        Path(config["store"]), (RUN, ""), QUESTION | {"actions": [PUSH, MERGE]}
    )
    shown = page(config, "GET", "/", VIEW).text
    assert "Approve all" not in shown and "Approve only" not in shown
    assert "Approve push 1" in shown and "Approve merge 2" in shown
    for number in (single, older):
        assert press(config, number, action="all").status == 400
        assert board_store.read(Path(config["store"]), (RUN, ""), number)["answer"] is None


def test_wrong_expect_shape_keeps_the_press(config, monkeypatch, tmp_path, capsys):
    number = posted(monkeypatch, capsys, PUSH, MERGE)
    assert press(config, number, action="all").status == 303
    for wrong in (SHOWN_PUSH, [SHOWN_PUSH], [SHOWN_PUSH, SHOWN_MERGE, None], [SHOWN_PUSH, "push"]):
        assert pickup(tmp_path, capsys, number, wrong, "--once") == (1, None)
    assert board.main(["pickup", "--run", RUN, "--number", str(number), "--once"]) == 1
    assert capsys.readouterr().out == ""
    code, printed = pickup(tmp_path, capsys, number, [SHOWN_PUSH, SHOWN_MERGE], "--once")
    assert code == 0 and len(printed["approved"]) == 2


def test_all_press_is_stored_so_an_older_board_approves_nothing(config, monkeypatch, capsys):
    number = posted(monkeypatch, capsys, PUSH, MERGE)
    assert press(config, number, action="all", note="Both.").status == 303
    row = next(row for row in board_store.board(Path(config["store"])) if row["number"] == number)
    assert json.loads(row["answer"]) | {"source": None} == {
        "type": "action",
        "value": None,
        "note": "Both.",
        "all": True,
        "source": None,
    }
    done = page(config, "GET", "/", VIEW).text
    assert f'Approved push</p><pre class="code">{PUSH_COMMAND}</pre>' in done
    assert f'Approved merge</p><pre class="code">{MERGE_COMMAND}</pre>' in done


@pytest.mark.parametrize("flag", [False, "yes", True, "twice"])
def test_approve_all_needs_two_or_three_distinct_actions_and_true(config, flag):
    """One press must never approve the same command twice."""
    listed = {True: [PUSH], "twice": [PUSH, MERGE, PUSH]}.get(flag, [PUSH, MERGE])
    flag = True if flag == "twice" else flag
    with pytest.raises(board_store.Refused):
        board_store.post(
            Path(config["store"]), (RUN, ""), QUESTION | {"actions": listed, "approve_all": flag}
        )


def test_approve_all_is_solid_and_approve_only_is_outlined(config, monkeypatch, capsys):
    posted(monkeypatch, capsys, PUSH, MERGE)
    shown = page(config, "GET", "/", VIEW).text
    assert shown.count('<summary class="button secondary">Approve only') == 2
    assert '<summary class="button">Approve all 2 actions</summary>' in shown
    assert 'value="all">Confirm: approve all 2 actions' in shown


def test_each_action_is_a_panel_and_its_approval_needs_a_second_tap(config):
    single.post(config, PUSH)
    shown = page(config, "GET", "/", VIEW).text
    panel = shown.split('<div class="action">')[1].split("</div>")[0]
    assert f'<pre class="code">{PUSH_COMMAND}</pre>' in panel and f"once to {REMOTE}" in panel
    target = PUSH["target"]
    assert f"Branch {target['branch']} at {target['head'][:12]}" in panel
    # The first tap only opens the details, the real submit button sits inside it.
    assert panel.index("<summary") < panel.index('<button name="action" value="1">')
    assert "Confirm: approve" in panel and "<summary" in panel
    assert shown.count('name="action"') == 1
    assert 'class="ghost">Send only the note' in shown


def test_merge_panel_names_the_pull_request_head_apart_from_the_base_branch(config):
    """Bug: the panel said the base branch was at the pull request's head commit."""
    single.post(config, MERGE)
    shown = page(config, "GET", "/", VIEW).text
    panel = shown.split('<div class="action">')[1].split("</div>")[0]
    target = MERGE["target"]
    assert f"Pull request head {target['head'][:12]}" in panel
    assert f"Base commit {target['base'][:12]}" in panel
    assert f"Branch {target['branch']} at" not in panel


@pytest.mark.parametrize(
    "action,field,other",
    [
        (MERGE, "base", "c" * 40),
        ({"kind": "commit", "target": COMMIT_TARGET, "text": "Add it"}, "tree", "e" * 40),
        (GITLAB_UPDATE, "updated_at", "2026-11-25T10:00:01Z"),
    ],
)
def test_actions_that_pickup_tells_apart_show_different_panels(action, field, other):
    """Bug: two merges onto different base commits looked alike, so the press chose blind."""
    changed = action | {"target": action["target"] | {field: other}}
    first, second = (
        board_web._panels(board_actions.actions([shown], False)) for shown in (action, changed)
    )
    assert first != second and other[:12] in second
