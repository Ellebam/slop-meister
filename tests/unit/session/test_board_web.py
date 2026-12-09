"""The operator page answers one login, takes its own form once and executes only its own script."""

from html.parser import HTMLParser
import json
from pathlib import Path
import subprocess
from types import SimpleNamespace
from urllib.parse import urlencode

import pytest

from slopmeister.session import board_service, board_store, board_style, board_web
from tests.support.board import FORM, OPERATOR, ORIGIN, QUESTION, RUN, page, settings, token

MARKUP = '<script>alert(1)</script><img src=x onerror="alert(2)">'
LOGIN = {board_service.LOGIN_HEADER: OPERATOR}


@pytest.fixture
def config(tmp_path):
    return settings(tmp_path)


def ask(config, **changes):
    return board_store.post(Path(config["store"]), (RUN, ""), QUESTION | changes)


def submit(config, number, headers=None, login=LOGIN, **fields):
    """The board's own form as a browser behind Tailscale Serve sends it."""
    store = Path(config["store"])
    body = urlencode({"token": token(store, number), "choice": "1"} | fields).encode()
    sent = {**login, "Origin": ORIGIN, "Content-Type": FORM, "Content-Length": len(body)}
    return page(config, "POST", f"/answer/{number}", sent | (headers or {}), body)


def answer(config, number):
    return board_store.read(Path(config["store"]), (RUN, ""), number)["answer"]


@pytest.mark.parametrize(
    "headers",
    [
        {},
        {board_service.LOGIN_HEADER: "family@example.test"},
        {board_service.LOGIN_HEADER: ""},
        {"Tailscale-User-Name": OPERATOR},
    ],
)
def test_visitor_without_the_operator_login_sees_no_question(config, headers):
    number = ask(config)
    reply = page(config, "GET", "/", headers)
    assert reply.status == 403 and QUESTION["title"] not in reply.text
    assert submit(config, number, login=headers).status == 403
    assert answer(config, number) is None


def test_two_login_headers_are_refused_instead_of_trusting_one(config):
    ask(config)
    twice = [
        (board_service.LOGIN_HEADER, OPERATOR),
        (board_service.LOGIN_HEADER, "family@example.test"),
    ]
    reply = page(config, "GET", "/", twice)
    assert reply.status == 403 and QUESTION["title"] not in reply.text


@pytest.mark.parametrize(
    ("mac_pin", "submit_device", "expected_source"),
    [
        ("mac", "mac", "mac"),
        ("mac", "phone", "phone"),
        ("mac", "other", None),
        ("phone", "phone", None),
    ],
    ids=["mac-login", "phone", "other-device", "ambiguous-pins"],
)
def test_answer_source_matches_the_pinned_device_at_submit(
    config, monkeypatch, mac_pin, submit_device, expected_source
):
    config.update(operator_phone_device_id="phone", operator_device_id=mac_pin)
    peer = {"X-Forwarded-For": "192.0.2.3"}
    node = {"StableID": "phone", "Addresses": ["192.0.2.3/32"]}

    def whois(command, **kwargs):
        assert command[-1] == "192.0.2.3"
        return SimpleNamespace(stdout=json.dumps({"Node": node}).encode())

    monkeypatch.setattr(board_service.subprocess, "run", whois)
    number = ask(config)
    assert page(config, "GET", "/", LOGIN | peer).status == 200
    node["StableID"] = submit_device
    assert submit(config, number, headers=peer).status == 303
    stored = answer(config, number)
    if expected_source is None:
        assert "source" not in stored
    else:
        assert stored["source"] == expected_source


@pytest.mark.parametrize("addr", ["100.77.8.9", "fd7a:115c:a1e0::1234"])
def test_mac_identity_is_resolved_again_at_submit(config, monkeypatch, addr):
    config["operator_device_id"] = "this-mac"
    headers = {"X-Forwarded-For": addr}
    number = ask(config)
    node = {"StableID": "this-mac", "Addresses": [f"{addr}/{128 if ':' in addr else 32}"]}

    def whois(command, **kwargs):
        assert command == ["/usr/bin/tailscale", "whois", "--json", addr]
        return SimpleNamespace(stdout=json.dumps({"Node": node}).encode())

    monkeypatch.setattr(board_service.subprocess, "run", whois)
    assert page(config, "GET", "/", headers).status == 200
    node["StableID"] = "other-mac"
    assert page(config, "GET", "/", headers).status == 403
    assert submit(config, number, login=headers).status == 403
    assert answer(config, number) is None
    node["StableID"] = "this-mac"
    addresses = node["Addresses"]
    node["Addresses"] = []
    assert submit(config, number, login=headers).status == 403
    assert answer(config, number) is None
    node["Addresses"] = addresses
    assert submit(config, number, login=headers).status == 303
    assert answer(config, number)["option"] == QUESTION["options"][0]
    assert answer(config, number)["source"] == "mac"


@pytest.mark.parametrize(
    "headers",
    [
        [],
        [("X-Forwarded-For", "100.77.8.9, 100.77.8.8")],
        [("X-Forwarded-For", "100.77.8.9")] * 2,
        [("X-Forwarded-For", "100.77.8.9"), (board_service.LOGIN_HEADER, "other@example.test")],
        [("X-Forwarded-For", "100.77.8.9"), ("Tailscale-Funnel-Request", "?1")],
        [(board_service.LOGIN_HEADER, OPERATOR), ("Tailscale-Funnel-Request", "?1")],
    ],
)
def test_mac_path_refuses_ambiguous_or_public_metadata(config, monkeypatch, headers):
    config["operator_device_id"] = "this-mac"
    monkeypatch.setattr(
        board_service.subprocess, "run", lambda *a, **kw: pytest.fail("unexpected lookup")
    )
    assert page(config, "GET", "/", headers).status == 403


def test_unavailable_lookup_closes_mac_path_and_preserves_phone(config, monkeypatch):
    def unavailable(*args, **kwargs):
        raise subprocess.TimeoutExpired("whois", 2)

    monkeypatch.setattr(board_service.subprocess, "run", unavailable)
    config["operator_device_id"] = "this-mac"
    assert page(config, "GET", "/", {"X-Forwarded-For": "100.77.8.9"}).status == 403
    assert page(config, "GET", "/", LOGIN).status == 200
    assert submit(config, ask(config)).status == 303


def test_operator_sees_agent_text_escaped_and_only_the_board_script_is_authorized(config):
    ask(config, title=MARKUP, context=MARKUP, recommendation=MARKUP, options=[MARKUP])
    reply = page(config, "GET", "/", LOGIN)
    assert reply.status == 200
    assert (
        reply.text.count("<script") == 1
        and "<img" not in reply.text
        and 'onerror="' not in reply.text
    )
    # The title, context, recommendation, option and the agree button that repeats the option.
    assert reply.text.count("&lt;script&gt;alert(1)&lt;/script&gt;") == 5
    policy = reply.headers["Content-Security-Policy"]
    assert (
        "default-src 'none'" in policy
        and f"script-src 'sha256-{board_style.SCRIPT_HASH}';" in policy
    )
    assert "'unsafe-inline'" not in policy and "form-action 'self'" in policy
    assert reply.headers["Cache-Control"] == "no-store"


def test_queue_index_escapes_the_titles_it_repeats(config):
    """The index of two or more questions writes each title a second time, outside its question."""
    ask(config, title=MARKUP), ask(config, title=MARKUP)
    text = page(config, "GET", "/", LOGIN).text
    assert text.count("<script") == 1 and "<img" not in text
    assert text.count("&lt;script&gt;alert(1)&lt;/script&gt;") == 4


def test_own_form_reaches_the_board_with_an_origin_a_browser_really_sends(config):
    """Under no-referrer a browser sends "Origin: null" and every real submit was refused."""
    assert board_style.HEADERS["Referrer-Policy"] == "same-origin"
    number = ask(config)
    reply = submit(config, number, choice="2", note="with a note")
    assert reply.status == 303 and reply.headers["Location"] == f"/?saved={number}#saved"
    assert answer(config, number) == {"choice": 2, "option": "Good morning", "note": "with a note"}
    shown = page(config, "GET", "/", LOGIN).text
    assert "Decision board: 0 open" in shown and "Good morning" in shown and "<form" not in shown


def test_later_submit_gets_the_already_answered_page_and_changes_nothing(config):
    number = ask(config)
    assert submit(config, number, choice="3").status == 303
    reply = submit(config, number, choice="1")
    assert reply.status == 409 and "The first answer stays." in reply.text
    assert answer(config, number)["choice"] == 3


def test_submit_for_a_withdrawn_question_says_it_is_gone(config):
    number = ask(config)
    form = token(Path(config["store"]), number)
    board_store.remove(Path(config["store"]), (RUN, ""), number)
    body = urlencode({"token": form, "choice": "1"}).encode()
    sent = {**LOGIN, "Origin": ORIGIN, "Content-Type": FORM, "Content-Length": len(body)}
    reply = page(config, "POST", f"/answer/{number}", sent, body)
    assert reply.status == 404 and "withdrew it or picked up the answer" in reply.text


@pytest.mark.parametrize(
    "headers,fields,status",
    [
        ({"Origin": "https://other.example.test"}, {}, 403),
        ({"Origin": "null"}, {}, 403),
        ({"Origin": "http://localhost"}, {}, 403),
        ({}, {"token": "guessed"}, 400),
        ({}, {"token": ""}, 400),
        ({}, {"choice": "9"}, 400),
        ({}, {"choice": "one"}, 400),
        ({}, {"choice": "", "note": ""}, 400),
        ({"Content-Type": "text/plain"}, {}, 400),
        ({"Content-Type": "multipart/form-data; boundary=x"}, {}, 400),
        ({"Content-Length": "1024"}, {"note": "An unfinished answer"}, 400),
        ({"Content-Length": str(board_service.MAX_BODY + 1)}, {}, 400),
        ({"Content-Length": "-1"}, {}, 400),
        ({}, {"extra": "1", "more": "2", "fields": "3"}, 400),
    ],
)
def test_foreign_or_malformed_submit_changes_nothing(config, headers, fields, status):
    number = ask(config)
    reply = submit(config, number, headers=headers, **fields)
    assert reply.status == status and "Location" not in reply.headers
    assert answer(config, number) is None


def test_send_with_nothing_chosen_tells_the_operator_what_is_missing(config):
    number = ask(config)
    reply = submit(config, number, choice="", note="  ")
    assert reply.status == 400 and "Choose an option or write an answer" in reply.text
    assert answer(config, number) is None


def test_malformed_form_explains_why_the_answer_was_not_saved(config):
    number = ask(config)
    body = b"choice"
    headers = {**LOGIN, "Origin": ORIGIN, "Content-Type": FORM, "Content-Length": len(body)}
    reply = page(config, "POST", f"/answer/{number}", headers, body)
    assert reply.status == 400 and "Location" not in reply.headers
    assert "The board could not read this form." in reply.text
    assert answer(config, number) is None


def test_submit_without_an_origin_header_is_refused(config):
    number = ask(config)
    body = urlencode({"token": token(Path(config["store"]), number), "choice": "1"}).encode()
    sent = {**LOGIN, "Content-Type": FORM, "Content-Length": len(body)}
    assert page(config, "POST", f"/answer/{number}", sent, body).status == 403
    assert answer(config, number) is None


@pytest.mark.parametrize("method", ["PUT", "DELETE", "PATCH", "OPTIONS", "HEAD"])
def test_other_methods_are_refused(config, method):
    number = ask(config)
    reply = page(config, method, f"/answer/{number}", {**LOGIN, "Origin": ORIGIN})
    assert reply.status == 501
    assert answer(config, number) is None


@pytest.mark.parametrize("path", ["/answer/1", "/board.sqlite", "/../etc/passwd", "/?debug=1"])
def test_board_has_one_page(config, path):
    ask(config)
    reply = page(config, "GET", path, LOGIN)
    assert reply.status == 404 and QUESTION["title"] not in reply.text


def test_queue_of_several_questions_links_each_and_free_text_only_form_requires_text(config):
    first, second = ask(config, title="First question"), ask(config, title="No options", options=[])
    text = page(config, "GET", "/", LOGIN).text
    assert "Decision board: 2 open" in text
    assert text.index(f'href="#q{second}"') < text.index(f'href="#q{first}"')
    assert f'id="q{first}"' in text and f'id="q{second}"' in text
    form = text[text.index(f'action="/answer/{second}"') : text.index("</form>")]
    assert 'type="radio"' not in form and " required>" in form


def test_error_and_not_found_pages_share_one_surface_with_a_way_back(config):
    gone = page(config, "GET", "/nothing", LOGIN)
    assert gone.status == 404 and 'class="surface" role="alert"' in gone.text
    assert 'class="button secondary" href="/">Back to the board</a>' in gone.text
    other = board_web.message("Refused", "No.")
    assert 'class="surface"' in other and "Back to the board" in other


def test_saved_line_sits_above_the_next_open_question_only_for_an_answered_one(config):
    first, second = ask(config, title="Older made-up"), ask(config, title="Newer made-up")
    assert submit(config, first).status == 303
    shown = page(config, "GET", f"/?saved={first}", LOGIN).text
    assert f"Answer to {first} saved" in shown and shown.index("saved") < shown.index(
        f'id="q{second}"'
    )
    assert "saved</p>" not in page(config, "GET", f"/?saved={second}", LOGIN).text
    assert "saved</p>" not in page(config, "GET", "/?saved=99", LOGIN).text
    for target in ("/?saved=x", "/?saved=1&saved=2", "/?other=1", "/other"):
        assert page(config, "GET", target, LOGIN).status == 404


def test_refused_answer_keeps_the_draft_beside_its_own_card(config):
    number = ask(config, options=["One", "Two", "Three"], input={"type": "rank"})
    body = urlencode(
        [
            ("token", token(Path(config["store"]), number)),
            *[("value", value) for value in ("1", "1", "2")],
            ("note", "Keep <this> text"),
        ]
    ).encode()
    sent = {**LOGIN, "Origin": ORIGIN, "Content-Type": FORM, "Content-Length": len(body)}
    reply = page(config, "POST", f"/answer/{number}", sent, body)
    assert reply.status == 400
    assert "Each option can be chosen only once" in reply.text
    card = reply.text.split(f'id="q{number}"')[1].split("</article>")[0]
    assert "Keep &lt;this&gt; text" in card and card.count(" selected") == 3
    assert f'<a href="#q{number}">' in reply.text and "error" in card and "hidden>" not in card


class Forms(HTMLParser):
    """Which form each button of a card sends, and which fields that form holds."""

    def __init__(self) -> None:
        super().__init__()
        self.card = self.form = None
        self.fields: dict[str, set[str]] = {}
        self.buttons: list[tuple[str, str]] = []

    def handle_starttag(self, tag: str, attrs: list) -> None:
        named = dict(attrs)
        if tag == "article":
            self.card = named["id"]
        if tag == "form":
            self.form = named["id"]
            self.fields.setdefault(self.form, set())
        if tag == "button":
            self.buttons.append((self.card, named.get("form", self.form)))
        owner = named.get("form", self.form)
        if owner and "name" in named:
            self.fields.setdefault(owner, set()).add(named["name"])

    def handle_endtag(self, tag: str) -> None:
        if tag == "form":
            self.form = None


def test_first_option_is_marked_recommended_and_agreeing_is_one_tap(config):
    """Bug: Agree was a form of its own, so it sent the choice without the typed note."""
    number = ask(config)
    ask(config)
    shown = page(config, "GET", "/", LOGIN).text
    assert shown.count('class="tag">Recommended</span>') == 2
    assert '<button class="secondary" form="f1" name="agree" value="1">Agree: Hello' in shown
    forms = Forms()
    forms.feed(shown)
    assert sorted(forms.buttons) == [("q1", "f1"), ("q1", "f1"), ("q2", "f2"), ("q2", "f2")]
    assert all({"token", "note"} <= forms.fields[form] for _, form in forms.buttons)
    assert submit(config, number, note="").status == 303
    ask(config, recommendation="")
    third = page(config, "GET", "/", LOGIN).text.split('id="q3"')[1].split("</article>")[0]
    assert "<form" in third and "Agree:" not in third


def test_index_rows_have_one_meta_line_and_cards_link_back_to_the_queue(config):
    ask(config, title="Older made-up")
    ask(config, title="Newer made-up")
    shown = page(config, "GET", "/", LOGIN).text
    assert '<nav id="queue"' in shown and shown.count('href="#queue"') == 2
    row = shown.split('<nav id="queue"')[1].split("</li>")[0]
    assert row.count('class="meta"') == 1 and row.index('class="title"') < row.index('class="meta"')


def test_style_uses_the_tokens_the_visual_system_names():
    for token_name in ("--surface", "--bad", "--ok", "--off", "--s1", "--s6"):
        assert token_name in board_style.STYLE
    assert "color-scheme: light dark" in board_style.STYLE
    assert "@media (hover: hover)" in board_style.STYLE
    assert board_style.STYLE.count(":hover") == board_style.STYLE.split("@media (hover: hover)")[
        1
    ].count(":hover")
    assert "cursor: not-allowed" in board_style.STYLE
