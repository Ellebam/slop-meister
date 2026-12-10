"""The operator removes an open question once, through the data route, and its Run learns of it."""

import json
from pathlib import Path
from types import SimpleNamespace
from urllib.parse import urlencode

import pytest

from slopmeister.session.decision_board import store as board_store
from slopmeister.session.decision_board import web as board_web
from tests.support.board import FORM, OPERATOR, ORIGIN, QUESTION, RUN, page, rows, settings, token
from tests.unit.session.test_board_actions import MERGE, PUSH
from tests.unit.session.test_board_actions import QUESTION as ACTIONS

LOGIN = {board_web.LOGIN_HEADER: OPERATOR}
GONE = "was removed from the board by the operator, drop it and post a new question only if"


@pytest.fixture
def store(tmp_path):
    return tmp_path / "board.sqlite"


def posted(store, question=QUESTION):
    return board_store.post(store, (RUN, ""), (question, ""))


def state(store, number):
    return {item["number"]: item["state"] for item in board_store.listing(store, RUN)}.get(number)


def test_first_of_an_answer_and_a_removal_wins_and_the_loser_learns_which(store):
    answered, removed = posted(store), posted(store, QUESTION | {"title": "Removed"})
    with pytest.raises(board_store.Refused, match="out of date"):
        board_store.dismiss(store, removed, "guessed")
    assert state(store, removed) == "open"
    fields = {"choice": ["1"], "note": [""]}
    assert (
        board_store.answer(store, board_store.Submission(answered, token(store, answered), fields))
        == "stored"
    )
    assert board_store.dismiss(store, answered, token(store, answered)) == "taken"
    assert board_store.read(store, board_store.ReadRequest(RUN, answered))["answer"]["choice"] == 1
    assert board_store.dismiss(store, removed, token(store, removed)) == "stored"
    # A stale tab's untouched form learns of the removal instead of being asked for an answer.
    assert (
        board_store.answer(store, board_store.Submission(removed, token(store, removed), {}))
        == "removed"
    )
    assert board_store.dismiss(store, removed, token(store, removed)) == "removed"
    assert state(store, removed) == "removed"


@pytest.mark.parametrize(
    "call",
    [
        lambda store, number: board_store.read(store, board_store.ReadRequest(RUN, number)),
        lambda store, number: board_store.read(
            store, board_store.ReadRequest(RUN, number, consume=True)
        ),
    ],
    ids=["pickup", "take"],
)
@pytest.mark.parametrize("approve_all", [False, True], ids=["question", "approve-all"])
def test_pickup_reports_the_removal_once_before_any_action_check(store, call, approve_all):
    """An old client prints this refusal too, and a take without an expect list must not hide it."""
    question = QUESTION
    if approve_all:
        question = ACTIONS | {"actions": [PUSH, MERGE], "approve_all": True}
    number = posted(store, question)
    board_store.dismiss(store, number, token(store, number))
    assert board_store.pending(store) == [
        {"number": number, "run": RUN, "environment": "", "removed": 1}
    ]
    with pytest.raises(board_store.Refused, match=GONE):
        call(store, number)
    with pytest.raises(board_store.Refused, match=f"no question {number} for this Run"):
        call(store, number)


def test_withdraw_of_a_removed_question_succeeds(store):
    number = posted(store)
    board_store.dismiss(store, number, token(store, number))
    assert board_store.withdraw(store, RUN, number) == number
    assert rows(store) == []


def remove(config, number, headers=None, form=None, login=LOGIN):
    """A remove press as Ikarus Decisions sends it, with the card's draft."""
    form = form if form is not None else token(Path(config["store"]), number)
    body = urlencode({"token": form, "note": "half a draft"}).encode()
    sent = {**login, "Origin": ORIGIN, "Content-Type": FORM, "Content-Length": len(body)}
    return page(config, "POST", f"/api/remove/{number}", {**sent, **(headers or {})}, body)


@pytest.mark.parametrize(
    "headers,form,status",
    [
        ({"Origin": "https://other.example.test"}, None, 403),
        ({"Origin": "null"}, None, 403),
        ({board_web.LOGIN_HEADER: "family@example.test"}, None, 403),
        ({"Tailscale-Funnel-Request": "?1"}, None, 403),
        ({}, "guessed", 400),
        ({}, "", 400),
    ],
)
def test_removal_needs_the_operator_the_board_origin_and_the_cards_token(
    tmp_path, headers, form, status
):
    config = settings(tmp_path)
    number = posted(Path(config["store"]))
    reply = remove(config, number, headers, form)
    assert reply.status == status and QUESTION["title"] not in reply.text
    assert state(Path(config["store"]), number) == "open"


@pytest.mark.parametrize(
    "login,device,removed",
    [
        ({}, "mac", True),
        (LOGIN, "mac", False),
        (LOGIN, "phone", True),
        (LOGIN, "unpinned-phone", True),
    ],
    ids=["mac-device", "login-on-mac", "login-on-phone", "login-without-phone-pin"],
)
def test_the_mac_removes_and_a_login_away_from_the_pinned_phone_cannot(
    tmp_path, monkeypatch, login, device, removed
):
    # Without a phone pin, a login removes from any device, as the board did before the Mac could.
    pins = {} if device == "unpinned-phone" else {"operator_phone_device_id": "phone"}
    config = settings(tmp_path, operator_device_id="mac", **pins)
    node = {"Node": {"StableID": device, "Addresses": ["192.0.2.3/32"]}}
    reply = SimpleNamespace(stdout=json.dumps(node).encode())
    monkeypatch.setattr(board_web.subprocess, "run", lambda command, **kwargs: reply)
    number = posted(Path(config["store"]))
    sent = remove(config, number, {"X-Forwarded-For": "192.0.2.3"}, login=login)
    if removed:
        assert sent.status == 200 and state(Path(config["store"]), number) == "removed"
    else:
        error = json.loads(sent.text)["error"]
        assert sent.status == 400 and error == "remove questions on your phone or your Mac"
        assert state(Path(config["store"]), number) == "open"
