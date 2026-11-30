"""The phone first screen, queue, refresh, tables and controls of the board in a real browser."""

import json

import pytest

from slopmeister.session import board_store
from tests.native.board.conftest import DESKTOP, PHONE, SIZES

pytestmark = [pytest.mark.xdist_group("board-browser"), pytest.mark.native]
SLIDER = {"type": "range", "min": 0, "max": 100}
WORD = "x" * 150
TABLE = {"headers": ["Name", "Value"], "rows": [[WORD, "short"], ["second", "row"]]}


def quote(selector):
    return json.dumps(selector)


def rect(tab, selector, key="top"):
    return tab.eval(f"document.querySelector({quote(selector)}).getBoundingClientRect().{key}")


def style(tab, selector, name):
    return tab.eval(f"getComputedStyle(document.querySelector({quote(selector)}))[{quote(name)}]")


def colour(tab, token):
    """What a custom property such as --go computes to, as the browser writes a colour."""
    return tab.eval(
        "(() => { const e = document.createElement('i'); e.style.color = 'var(" + token + ")';"
        "document.body.append(e); const c = getComputedStyle(e).color; e.remove(); return c; })()"
    )


@pytest.mark.parametrize("count", [10, 50])
def test_phone_first_question_starts_near_the_top_and_rows_keep_one_meta_line(board, show, count):
    for index in range(count):
        board.ask(
            plot="slopmeister",
            title=f"Made-up question {index + 1} with a title long enough to need two lines",
        )
    tab = show(PHONE)
    assert 0 < rect(tab, f"main > #q{count}") < PHONE[1] * 1.2
    # Number, plot and age share one line under the title, and the title keeps to two lines.
    tops = tab.eval(
        "[...document.querySelectorAll('nav a')].map((a) => [...a.querySelector('.meta')"
        ".children].map((c) => Math.round(c.getBoundingClientRect().top)))"
    )
    assert len(tops) == count and all(max(row) - min(row) <= 2 and len(row) >= 3 for row in tops)
    assert tab.eval(
        "[...document.querySelectorAll('nav .title')].every((t) => t.offsetHeight <= 40)"
    )
    # The queue is bounded and scrolls on its own, so its last row stays reachable.
    assert rect(tab, "nav ol", "height") <= 240
    assert tab.eval(
        "(() => { const o = document.querySelector('nav ol');"
        "o.scrollTop = o.scrollHeight; return o.scrollTop > 0; })()"
    ) == (count > 5)


def test_each_card_links_back_to_the_queue_on_the_phone(board, show):
    for index in range(12):
        board.ask(title=f"Made-up question {index + 1}")
    tab = show(PHONE)
    tab.tap("#q1 .back")
    tab.wait("Math.abs(document.querySelector('#queue').getBoundingClientRect().top) < 24")
    assert tab.eval("location.hash") == "#queue"
    # A queue row reaches its card.
    tab.tap("nav a[href='#q5']")
    tab.wait("Math.abs(document.querySelector('#q5').getBoundingClientRect().top) < 24")


@SIZES
def test_refresh_keeps_the_place_and_the_draft_and_announces_the_new_question(board, show, size):
    for index in range(6):
        board.ask(title=f"Made-up question {index + 1}")
    tab = show(size)
    tab.eval("document.querySelector('#q2').scrollIntoView()")
    tab.type("#note2", "A draft being typed")
    place = tab.eval(
        "[Math.round(scrollY), document.activeElement.id, document.activeElement.value]"
    )
    board.ask(title="Made-up newcomer")
    tab.eval("syncBoard().then(() => true)")
    assert tab.eval("document.querySelector('.toast span').textContent") == "1 new question"
    assert tab.eval("document.querySelector('#q7')") is None
    assert tab.eval("document.querySelector('nav a[href=\"#q7\"]') !== null")
    after = tab.eval(
        "[Math.round(scrollY), document.activeElement.id, document.activeElement.value]"
    )
    assert abs(after[0] - place[0]) <= 1 and after[1:] == place[1:]
    tab.tap(".toast button")
    tab.wait("document.querySelector('main > #q7')")
    assert tab.eval("document.querySelector('.toast')") is None
    assert tab.eval("document.querySelector('.figure').textContent") == "7"


@SIZES
def test_a_wide_table_scrolls_sideways_and_never_breaks_a_word(board, show, size):
    board.ask(table=TABLE)
    tab = show(size)
    assert tab.eval(
        "(() => { const w = document.querySelector('.comparison');"
        "return w.scrollWidth > w.clientWidth; })()"
    )
    assert tab.eval("document.documentElement.scrollWidth <= innerWidth")
    assert (
        style(tab, "td", "overflowWrap") == "normal" and style(tab, "td", "wordBreak") == "normal"
    )
    # The long word fills its cell on one line.
    assert tab.eval(
        "(() => { const c = document.querySelector('td'); return c.scrollWidth <= c.clientWidth"
        " && c.getBoundingClientRect().height < 40; })()"
    )


@SIZES
def test_sliders_use_the_palette_with_a_touch_area_a_bold_value_and_the_ends_below(
    board, show, size
):
    board.ask(options=[], input=SLIDER, title="How many made-up units?")
    tab = show(size)
    assert tab.eval("document.querySelectorAll('input[type=range]').length") == 2
    assert style(tab, "input[type=range]", "accentColor") == colour(tab, "--go")
    assert rect(tab, "input[type=range]", "height") >= 44
    assert rect(tab, "input[type=range]", "width") >= 44
    assert int(style(tab, ".reading", "fontWeight")) >= 700
    label, reading = rect(tab, ".slider .row > span"), rect(tab, ".reading")
    assert abs(label - reading) <= 2
    assert rect(tab, ".slider .ends", "top") >= rect(tab, "input[type=range]", "bottom") - 1
    assert tab.eval("document.querySelector('.ends').textContent") == "0100"
    # Moving the slider updates the value shown and ticks the box that says to use it.
    tab.eval(
        "(() => { const i = document.querySelector('input[type=range]'); i.value = 30;"
        "i.dispatchEvent(new Event('input', {bubbles: true})); })()"
    )
    assert tab.eval("document.querySelector('.reading').textContent") == "30"
    assert tab.eval("document.querySelector('input[name=use]').checked")


@SIZES
def test_rank_selects_use_the_palette_and_allow_no_duplicate_choice(board, show, size):
    number = board.ask(options=["One", "Two", "Three"], input={"type": "rank"})
    tab = show(size)
    assert rect(tab, "select", "height") >= 44
    assert style(tab, "select", "backgroundColor") == colour(tab, "--surface")
    pick = (
        "(() => {{ const s = document.querySelectorAll('#q{n} select')[{i}]; s.value = '{v}';"
        "s.dispatchEvent(new Event('input', {{bubbles: true}})); }})()"
    )
    state = (
        f"[...document.querySelectorAll('#q{number} select')].map((s) =>"
        " [...s.options].filter((o) => o.disabled).map((o) => o.value).join())"
    )
    tab.eval(pick.format(n=number, i=0, v=2))
    assert tab.eval(state) == ["", "2", "2"]
    tab.eval(pick.format(n=number, i=1, v=3))
    assert tab.eval(state) == ["3", "2", "2,3"]
    tab.eval(pick.format(n=number, i=0, v=""))
    assert tab.eval(state) == ["3", "", "3"]


@SIZES
def test_a_closed_card_looks_disabled_and_hover_applies_only_where_a_pointer_hovers(
    board, show, size
):
    number = board.ask()
    board.ask(title="Another made-up")
    tab = show(size)
    send = f"#q{number} form > button"
    tab.hover(send)
    hovers = tab.eval("matchMedia('(hover: hover)').matches")
    assert hovers is (size == DESKTOP)
    assert style(tab, send, "filter") == ("brightness(1.1)" if hovers else "none")
    board_store.answer(board.store, number, board.token(number), {"choice": ["1"]})
    tab.type(f"#note{number}", "My late thought")
    tab.tap(send)
    tab.wait(f"document.querySelector('#q{number}').dataset.closed")
    assert style(tab, send, "cursor") == "not-allowed"
    assert style(tab, send, "backgroundColor") == colour(tab, "--off")
    assert tab.eval(f"document.querySelector('{send}').disabled")
    assert style(tab, f"#q{number} label.option", "cursor") == "not-allowed"
    tab.hover(send)
    assert style(tab, send, "filter") == "none"


@SIZES
def test_rendered_type_scale_and_touch_targets(board, show, size):
    board.ask(plot="slopmeister", table=TABLE, context="A line of context.")
    board.ask(title="Another made-up")
    tab = show(size)
    desktop = size == DESKTOP
    assert style(tab, "body", "fontSize") == "16px" and style(tab, "body", "lineHeight") == "24px"
    assert style(tab, "body", "fontFamily").startswith("ui-sans-serif")
    assert style(tab, "article > h2", "fontSize") == ("24px" if desktop else "22px")
    assert style(tab, "nav .meta", "fontSize") == "14px"
    assert style(tab, "nav .meta", "lineHeight") == "20px"
    assert style(tab, ".label", "fontSize") in ("12px", "13px")
    small = tab.eval(
        "[...document.querySelectorAll('button, summary.button, .button, select, .back, nav a,"
        " input[type=range], label.option')].map((e) => { const r = e.getBoundingClientRect();"
        "return [e.className || e.tagName, r.width, r.height]; })"
        ".filter(([, w, h]) => w > 0 && (w < 44 || h < 44))"
    )
    assert small == []
