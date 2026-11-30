"""Every text and control of the board passes WCAG AA, in the light and the dark scheme."""

import json

import pytest

from slopmeister.session import board_store
from tests.native.board.conftest import PHONE
from tests.native.board.test_answer_flow import MERGE, PUSH
from tests.native.board.test_layout import SLIDER, TABLE

pytestmark = [pytest.mark.xdist_group("board-browser"), pytest.mark.native]
TEXT = 4.5
PART = 3.0
# Selectors of text, then of the borders and fills that mark a control.
LABELLED = [
    "main article .text",
    ".meta",
    ".label",
    ".number",
    "nav .title",
    ".plot",
    ".tag",
    ".code",
    ".advice .text",
    ".reading",
    ".ends",
    "th",
    "td",
    ".done .mark",
    ".done article > h3",
    ".done .answer .text",
    ".notice",
    ".error",
    "button:not(:disabled)",
    "button.secondary",
    "button.ghost",
    "summary.button",
    "summary.button.secondary",
    "label.option",
    "select",
    "textarea",
    "input[type=range] + .ends",
    "a.back",
    ".toast",
    ".toast button",
    "[data-off]",
]
FRAMED = ["label.option", "select", "textarea", ".action", "button.secondary"]

PROBE = """
(() => {
  const parse = (value) => value.match(/[\\d.]+/g).map(Number);
  const mix = (top, bottom) => {
    const alpha = top[3] ?? 1;
    return [0, 1, 2].map((i) => top[i] * alpha + bottom[i] * (1 - alpha));
  };
  const backdrop = (element) => {
    const stack = [];
    for (let node = element; node; node = node.parentElement) {
      stack.push(parse(getComputedStyle(node).backgroundColor));
    }
    return stack.reverse().reduce((below, layer) => mix(layer, below), [255, 255, 255]);
  };
  const light = (rgb) => {
    const [r, g, b] = rgb.map((v) => { const c = v / 255;
      return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4; });
    return 0.2126 * r + 0.7152 * g + 0.0722 * b;
  };
  const ratio = (a, b) => {
    const [high, low] = [light(a), light(b)].sort((x, y) => y - x);
    return (high + 0.05) / (low + 0.05);
  };
  const text = (element) => ratio(mix(parse(getComputedStyle(element).color), backdrop(element)),
    backdrop(element));
  const edge = (element) => {
    const bg = backdrop(element.parentElement);
    const border = getComputedStyle(element).borderTopColor;
    return ratio(mix(parse(border), bg), bg);
  };
  window.measure = {text, edge};
})()
"""


def mixed_board(board):
    done = board.ask(title="Answered made-up question")
    board_store.answer(board.store, done, board.token(done), {"choice": ["1"]})
    board.ask(plot="slopmeister", title="Table question", table=TABLE, context="Some context.")
    board.ask(title="Approvals", options=[], actions=[PUSH, MERGE], approve_all=True)
    board.ask(title="Slider", options=[], input=SLIDER)
    board.ask(title="Rank", options=["One", "Two", "Three"], input={"type": "rank"})
    return done


def lowest(tab, selectors, kind):
    """The weakest ratio per selector that matches at least one visible element."""
    return tab.eval(
        f"""(() => {{
          const out = {{}};
          for (const selector of {json.dumps(selectors)}) {{
            for (const e of document.querySelectorAll(selector)) {{
              if (!e.getClientRects().length) continue;
              const r = measure.{kind}(e);
              out[selector] = Math.min(out[selector] ?? 99, r);
            }}
          }}
          return out;
        }})()"""
    )


@pytest.mark.parametrize("scheme", ["light", "dark"])
def test_text_and_controls_pass_aa_in_both_schemes(board, show, scheme):
    done = mixed_board(board)
    tab = show(PHONE, scheme, f"?saved={done}")
    assert tab.eval("matchMedia('(prefers-color-scheme: dark)').matches") is (scheme == "dark")
    tab.eval(PROBE)
    # Show the states a page has only after an action, so they are measured too.
    tab.eval(
        "(() => { const e = document.querySelector('.error'); e.textContent = 'A fault.';"
        "e.hidden = false; const b = document.createElement('button');"
        "b.textContent = 'Off'; b.disabled = true; b.dataset.off = 'yes';"
        "document.querySelector('main article').append(b);"
        "document.querySelector('.action .confirm > summary').parentElement.open = true;"
        "const t = document.createElement('div'); t.className = 'toast';"
        "t.innerHTML = '<span>1 new question</span><button>Show</button>';"
        "document.body.append(t); })()"
    )
    low = lowest(tab, LABELLED, "text")
    weak = {name: ratio for name, ratio in low.items() if ratio < (PART if "off" in name else TEXT)}
    assert not weak, weak
    assert "[data-off]" in low and ".done .mark" in low and ".notice" in low and ".error" in low
    framed = lowest(tab, FRAMED, "edge")
    assert {name: ratio for name, ratio in framed.items() if ratio < PART} == {}


@pytest.mark.parametrize("scheme", ["light", "dark"])
def test_every_plot_hue_keeps_its_chip_readable(board, show, scheme):
    board.ask(plot="slopmeister")
    tab = show(PHONE, scheme)
    tab.eval(PROBE)
    worst = tab.eval(
        "(() => { const chip = document.querySelector('.plot'); let worst = 99;"
        "for (let i = 0; i < 24; i += 1) { chip.className = 'plot h' + i;"
        "worst = Math.min(worst, measure.text(chip.querySelector('span'))); } return worst; })()"
    )
    assert worst >= TEXT
