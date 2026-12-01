"""A question that closes or fails while the operator is writing keeps what was typed."""

from slopmeister.session import board_store
from tests.native.board.conftest import DESKTOP, PHONE, SIZES
from tests.native.board.test_answer_flow import MERGE, PUSH
from tests.native.board.test_layout import colour, style

CLOSED = "document.querySelector('#q{n}').dataset.closed"


def withdraw(board, number):
    """Another device answers, so the question leaves the open list."""
    board_store.answer(board.store, number, board.token(number), {"note": ["Answered elsewhere"]})


@SIZES
def test_a_draft_typed_in_a_question_with_an_agree_button_survives_its_closing(board, show, size):
    number = board.ask()
    board.ask(title="Another made-up")
    tab = show(size)
    assert tab.eval(f"document.querySelectorAll('#q{number} form').length") == 1
    tab.type(f"#note{number}", "Keep this typing")
    tab.eval("document.activeElement.blur()")
    withdraw(board, number)
    tab.eval("syncBoard().then(() => true)")
    assert tab.eval(CLOSED.format(n=number))
    assert tab.eval(f"document.querySelector('#note{number}').value") == "Keep this typing"


@SIZES
def test_saving_skips_a_closed_card_and_opens_the_next_open_question(board, show, size):
    first, middle, last = board.ask(title="One"), board.ask(title="Two"), board.ask(title="Three")
    tab = show(size)
    tab.type(f"#note{middle}", "Late thought")
    withdraw(board, middle)
    tab.eval("syncBoard().then(() => true)")
    assert tab.eval(CLOSED.format(n=middle))
    tab.type(f"#note{last}", "Answer text")
    tab.tap(f"#q{last} form > button")
    tab.wait("document.querySelector('#saved')")
    assert tab.eval("document.querySelector('#saved').nextElementSibling.id") == f"q{first}"


@SIZES
def test_a_closed_rank_card_disables_its_selects_and_keeps_the_draft(board, show, size):
    number = board.ask(options=["One", "Two", "Three"], input={"type": "rank"})
    board.ask(title="Another made-up")
    tab = show(size)
    tab.type(f"#note{number}", "Keep this typing")
    withdraw(board, number)
    tab.eval("syncBoard().then(() => true)")
    assert tab.eval(CLOSED.format(n=number))
    assert tab.eval(f"[...document.querySelectorAll('#q{number} select')].every((s) => s.disabled)")
    assert tab.eval(f"document.querySelector('#note{number}').value") == "Keep this typing"


@SIZES
def test_a_temporary_service_fault_keeps_the_card_open_for_a_retry(board, show, size):
    number = board.ask()
    board.ask(title="Another made-up")
    tab = show(size)
    send = f"#q{number} form > button"
    tab.type(f"#note{number}", "Keep this typing")
    tab.eval("window.fetch = async () => new Response('down', {status: 503}); true")
    tab.tap(send)
    tab.wait(f"!document.querySelector('#q{number} .error').hidden")
    assert not tab.eval(CLOSED.format(n=number))
    assert not tab.eval(f"document.querySelector('{send}').disabled")
    assert tab.eval(f"document.querySelector('#note{number}').value") == "Keep this typing"


def test_a_card_gets_its_way_back_when_a_second_question_creates_the_queue(board, show):
    number = board.ask()
    tab = show(PHONE)
    back = f"getComputedStyle(document.querySelector('#q{number} .back')).display"
    assert tab.eval(back) == "none"
    board.ask(title="Made-up newcomer")
    tab.eval("syncBoard().then(() => true)")
    assert tab.eval(back) != "none"
    tab.tap(f"#q{number} .back")
    tab.wait("location.hash === '#queue'")


def test_a_closed_approval_button_keeps_its_disabled_look_under_the_pointer(board, show):
    number = board.ask(options=[], actions=[PUSH, MERGE], approve_all=True)
    board.ask(title="Another made-up")
    tab = show(DESKTOP)
    summary = f"#q{number} summary.button.secondary"
    tab.type(f"#note{number}", "Keep this typing")
    withdraw(board, number)
    tab.eval("syncBoard().then(() => true)")
    assert tab.eval(CLOSED.format(n=number))
    tab.hover(summary)
    assert tab.eval(f"document.querySelector('{summary}').matches(':hover')")
    assert style(tab, summary, "backgroundColor") == colour(tab, "--off")
