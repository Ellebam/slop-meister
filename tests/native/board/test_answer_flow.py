"""An answer sent from the page keeps the operator's place, gives feedback and stays safe to tap."""

import time

import pytest

from tests.native.board.conftest import PHONE, SIZES

pytestmark = [pytest.mark.xdist_group("board-browser"), pytest.mark.native]
SEND = "#q{} form > button"


def top(tab, selector):
    return tab.eval(f"document.querySelector({selector!r}).getBoundingClientRect().top")


@SIZES
def test_send_saves_the_answer_and_opens_the_next_question_with_drafts_kept(board, show, size):
    for title in ("First made-up", "Second made-up", "Third made-up"):
        board.ask(title=title)
    tab = show(size)
    tab.eval("window.sameDocument = true")
    tab.type("#note1", "A draft in another card")
    tab.tap("#q3 input[name=choice][value='2']")
    tab.tap(SEND.format(3))
    tab.wait("document.querySelector('#saved')")
    assert tab.eval("document.querySelector('#saved').textContent") == "Answer to 3 saved"
    assert board.answer(3)["option"] == "Good morning"
    # The next open question is directly under the saved line, and nothing reloaded.
    assert tab.eval("document.querySelector('#saved').nextElementSibling.id") == "q2"
    assert tab.eval("window.sameDocument === true")
    assert tab.eval("document.querySelector('#note1').value") == "A draft in another card"
    assert 0 <= top(tab, "#saved") < size[1] / 2
    tab.wait("document.querySelector('.done #q3') && !document.querySelector('main > #q3')")
    assert tab.eval("document.querySelector('.figure').textContent") == "2"


@SIZES
def test_agree_is_one_tap_and_stores_the_recommended_choice(board, show, size):
    number = board.ask()
    tab = show(size)
    tab.tap(f"#q{number} .agree button")
    tab.wait("document.querySelector('#saved')")
    assert board.answer(number)["choice"] == 1


@SIZES
def test_agree_sends_the_typed_note_with_the_choice(board, show, size):
    number = board.ask()
    tab = show(size)
    tab.type(f"#note{number}", "Yes, but only after CI is green")
    tab.tap(f"#q{number} .agree button")
    tab.wait("document.querySelector('#saved')")
    answer = board.answer(number)
    assert (answer["choice"], answer["note"]) == (1, "Yes, but only after CI is green")


def test_agree_sends_the_typed_note_without_the_page_script(board, show):
    number = board.ask()
    tab = show(PHONE)
    tab.type(f"#note{number}", "Yes, but only after CI is green")
    x, y = tab.center(f"#q{number} .agree button")
    tab.call("Emulation.setScriptExecutionDisabled", {"value": True})
    for kind in ("mousePressed", "mouseReleased"):
        tab.call(
            "Input.dispatchMouseEvent",
            {"type": kind, "x": x, "y": y, "button": "left", "clickCount": 1},
        )
    deadline = time.monotonic() + 10
    while board.answer(number) is None and time.monotonic() < deadline:
        time.sleep(0.1)
    tab.call("Emulation.setScriptExecutionDisabled", {"value": False})
    assert board.answer(number)["choice"] == 1
    assert board.answer(number)["note"] == "Yes, but only after CI is green"


@SIZES
def test_refused_answer_shows_the_fault_beside_its_card_and_keeps_the_draft(board, show, size):
    board.ask(title="Another made-up")
    number = board.ask(options=["One", "Two", "Three"], input={"type": "rank"})
    tab = show(size)
    for rank, option in enumerate(("1", "1", "2"), 1):
        tab.eval(
            f"(() => {{ const s = document.querySelectorAll('#q{number} select')[{rank - 1}];"
            f"s.value = '{option}'; s.dispatchEvent(new Event('input', {{bubbles: true}})); }})()"
        )
    tab.type(f"#note{number}", "Keep this note")
    # The page script blocks the same option in two ranks, so send what a browser without it would.
    tab.eval(f"document.querySelectorAll('#q{number} option').forEach((o) => (o.disabled = false))")
    tab.eval(f"document.querySelectorAll('#q{number} select')[1].value = '1'")
    tab.tap(SEND.format(number))
    tab.wait(f"!document.querySelector('#q{number} .error').hidden")
    assert "chosen only once" in tab.eval(
        f"document.querySelector('#q{number} .error').textContent"
    )
    assert board.answer(number) is None
    assert tab.eval(f"document.querySelector('#note{number}').value") == "Keep this note"
    box = tab.eval(
        f"(() => {{ const e = document.querySelector('#q{number} .error').getBoundingClientRect();"
        f"const b = document.querySelector('#q{number} form > button').getBoundingClientRect();"
        "return [e.bottom, b.top]; })()"
    )
    assert box[0] <= box[1]


@SIZES
def test_stale_send_names_the_reason_on_its_card_and_keeps_the_draft(board, show, size):
    number = board.ask()
    other = board.ask(title="Still open made-up")
    tab = show(size)
    from slopmeister.session import board_store

    assert (
        board_store.answer(board.store, number, board.token(number), {"choice": ["3"]}) == "stored"
    )
    tab.type(f"#note{number}", "My late thought")
    tab.tap(SEND.format(number))
    tab.wait(f"document.querySelector('#q{number}').dataset.closed")
    reason = tab.eval(f"document.querySelector('#q{number} .error').textContent")
    assert "already has an answer" in reason
    assert tab.eval(f"document.querySelector('#note{number}').value") == "My late thought"
    assert board.answer(number)["option"] == "No greeting"
    assert tab.eval(f"document.querySelector('#q{other}') !== null")


HEAD = "a" * 40
PUSH = {
    "kind": "push",
    "target": {
        "directory": "/work/repo",
        "remote": "git@example.test:owner/repo.git",
        "branch": "task-1",
        "head": HEAD,
    },
}
MERGE = {
    "kind": "merge",
    "target": {
        "forge": "github",
        "repository": "github.com/owner/repo",
        "pull_request": 7,
        "branch": "main",
        "head": HEAD,
        "base": "b" * 40,
    },
}


@SIZES
def test_an_approval_needs_a_second_tap_and_stores_exactly_that_action(board, show, size):
    number = board.ask(options=[], actions=[PUSH, MERGE], approve_all=True)
    tab = show(size)
    assert tab.eval("document.querySelector('.confirm').open") is False
    # The first tap opens the confirmation and stores nothing.
    tab.tap(f"#q{number} .action:nth-of-type(2) .confirm > summary")
    tab.wait(f"document.querySelectorAll('#q{number} .confirm')[1].open")
    assert board.answer(number) is None
    tab.tap(f"#q{number} .confirm[open] > button")
    tab.wait("document.querySelector('#saved')")
    stored = board.answer(number)
    assert stored["type"] == "action" and stored["value"] == 2 and "all" not in stored


@SIZES
def test_approve_all_needs_its_own_second_tap_and_approves_the_whole_batch(board, show, size):
    number = board.ask(options=[], actions=[PUSH, MERGE], approve_all=True)
    tab = show(size)
    tab.tap(f"#q{number} .action:last-of-type .confirm > summary")
    tab.wait(f"document.querySelectorAll('#q{number} .confirm')[2].open")
    assert board.answer(number) is None
    tab.tap(f"#q{number} .confirm[open] > button")
    tab.wait("document.querySelector('#saved')")
    assert board.answer(number)["all"] is True
