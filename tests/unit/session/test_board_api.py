"""The Ikarus page reads open questions and sends answers and removals through the data routes.

The board address has no page. It names Ikarus Decisions, and its old form routes store nothing.
"""

import json
from pathlib import Path
import subprocess
from types import SimpleNamespace
from urllib.parse import urlencode

import pytest

from slopmeister.session.decision_board import store as board_store
from slopmeister.session.decision_board import web as board_web
from tests.support.board import (
    FORM,
    OPERATOR,
    ORIGIN,
    QUESTION,
    RUN,
    page,
    rows,
    settings,
    token,
)

IKARUS = "https://ikarus.example.test"
LOGIN = {board_web.LOGIN_HEADER: OPERATOR}
PEER = {"X-Forwarded-For": "192.0.2.3"}


@pytest.fixture
def config(tmp_path):
    # A listed `null` must stay refused, because every opaque browser origin sends it.
    return settings(tmp_path, ikarus_origins=f"{IKARUS} https://ikarus-old.example.test:8444 null")


# The asking machine, which owns the question together with its Run.
ASKER = "mac"


def ask(config, **changes):
    return board_store.post(
        Path(config["store"]), (RUN, ASKER), (QUESTION | changes, "slopmeister")
    )


def state(config, number):
    listed = board_store.listing(Path(config["store"]), RUN, ASKER)
    return {item["number"]: item["state"] for item in listed}.get(number)


def questions(config, headers=None, caller=LOGIN):
    return page(config, "GET", "/api/questions", {"Origin": IKARUS, **caller, **(headers or {})})


def send(config, number, route="answer", headers=None, caller=LOGIN, **fields):
    """A form-encoded POST as the Ikarus page sends it."""
    if "token" not in fields:
        fields["token"] = token(Path(config["store"]), number)
    body = urlencode(fields, doseq=True).encode()
    sent = {"Origin": IKARUS, **caller, "Content-Type": FORM, "Content-Length": len(body)}
    return page(config, "POST", f"/api/{route}/{number}", {**sent, **(headers or {})}, body)


def stored(config, number):
    return board_store.read(
        Path(config["store"]), board_store.ReadRequest(RUN, number, environment=ASKER)
    )["answer"]


def whois(monkeypatch, device):
    node = {"Node": {"StableID": device, "Addresses": ["192.0.2.3/32"]}}
    reply = SimpleNamespace(stdout=json.dumps(node).encode())
    monkeypatch.setattr(board_web.subprocess, "run", lambda command, **kwargs: reply)


def test_a_listed_origin_reads_each_open_question_in_the_documented_shape(config):
    table = {"headers": ["Day"], "rows": [["Tuesday"]]}
    first = ask(config, input={"type": "rank"}, table=table)
    answered, removed, latest = (ask(config, title=f"Question {n}") for n in range(3))
    store = Path(config["store"])
    board_store.answer(
        store, board_store.Submission(answered, token(store, answered), {"choice": ["1"]})
    )
    board_store.dismiss(store, removed, token(store, removed))
    reply = questions(config)
    assert reply.status == 200
    assert reply.headers["Access-Control-Allow-Origin"] == IKARUS
    assert reply.headers["Vary"] == "Origin"
    assert reply.headers["Content-Type"] == "application/json"
    assert reply.headers["Cache-Control"] == "no-store"
    body = json.loads(reply.text)
    assert body["device"] == "none"
    assert [item["number"] for item in body["questions"]] == [latest, first]
    shown = body["questions"][1]
    posted = next(row["posted"] for row in rows(store) if row["number"] == first)
    assert shown == {
        "number": first,
        "token": token(store, first),
        "run": RUN,
        "environment": "mac",
        "plot": "slopmeister",
        **{name: QUESTION[name] for name in ("title", "context", "recommendation", "options")},
        "input": {"type": "rank"},
        "table": table,
        "actions": None,
        "approve_all": False,
        "images": [],
        "posted": posted,
    }
    assert body["questions"][0]["input"] == {"type": "single"}
    assert body["questions"][0]["table"] is None


@pytest.mark.parametrize("device,shown", [("mac", "mac"), ("phone", "phone"), ("other", "none")])
def test_the_read_names_the_device_of_this_request(config, monkeypatch, device, shown):
    config.update(operator_device_id="mac", operator_phone_device_id="phone")
    whois(monkeypatch, device)
    assert json.loads(questions(config, PEER).text)["device"] == shown


@pytest.mark.parametrize(
    "origin",
    ["https://evil.example.test", "null", None, f"{IKARUS}:444", "http://ikarus.example.test"],
    ids=["foreign", "null", "missing", "other-port", "plain-http"],
)
def test_an_origin_outside_the_list_can_neither_read_nor_send(config, origin):
    number = ask(config)
    headers = {"Origin": origin} if origin else {}
    read = page(config, "GET", "/api/questions", {**LOGIN, **headers})
    assert read.status == 403 and "Access-Control-Allow-Origin" not in read.headers
    assert json.loads(read.text) == {"error": "this page may not use the board"}
    for route in ("answer", "remove"):
        sent = page(
            config,
            "POST",
            f"/api/{route}/{number}",
            {**LOGIN, **headers, "Content-Type": FORM, "Content-Length": "0"},
        )
        assert sent.status == 403 and "Access-Control-Allow-Origin" not in sent.headers
    assert state(config, number) == "open"


def test_the_board_origin_is_allowed_and_an_unset_list_allows_only_it(tmp_path):
    config = settings(tmp_path)
    ask(config)
    allowed = page(config, "GET", "/api/questions", {"Origin": ORIGIN, **LOGIN})
    assert allowed.status == 200 and allowed.headers["Access-Control-Allow-Origin"] == ORIGIN
    assert questions(config).status == 403


@pytest.mark.parametrize(
    "caller",
    [
        {board_web.LOGIN_HEADER: "family@example.test"},
        {**LOGIN, "Tailscale-Funnel-Request": "?1"},
        PEER,
    ],
    ids=["other-login", "funnel", "peer-not-the-pinned-mac"],
)
def test_a_listed_origin_without_the_operator_learns_nothing_and_changes_nothing(
    config, monkeypatch, caller
):
    config.update(operator_device_id="mac")
    whois(monkeypatch, "other")
    number = ask(config)
    store = Path(config["store"])
    read = page(config, "GET", "/api/questions", {"Origin": IKARUS, **caller})
    assert read.status == 403 and "Access-Control-Allow-Origin" not in read.headers
    assert json.loads(read.text) == {"error": "this board answers its operator only"}
    body = urlencode({"token": token(store, number), "choice": "1"}).encode()
    for route in ("answer", "remove"):
        form = {"Content-Type": FORM, "Content-Length": len(body)}
        headers = {"Origin": IKARUS, **caller, **form}
        sent = page(config, "POST", f"/api/{route}/{number}", headers, body)
        assert sent.status == 403 and "Access-Control-Allow-Origin" not in sent.headers
    assert state(config, number) == "open"


def test_each_outcome_comes_back_as_json(config):
    answered, removed = ask(config, title="Answered"), ask(config, title="Removed")
    stale = send(config, answered, token="guessed", choice="1")
    assert stale.status == 400 and stale.headers["Access-Control-Allow-Origin"] == IKARUS
    error = "this form is out of date, reload the board"
    assert json.loads(stale.text) == {"number": answered, "error": error}
    assert state(config, answered) == "open"
    for route, number, outcome in [
        ("answer", answered, "stored"),
        ("answer", answered, "taken"),
        ("remove", answered, "taken"),
        ("remove", removed, "stored"),
        ("answer", removed, "removed"),
    ]:
        choice = "3" if outcome == "stored" else "1"
        reply = send(config, number, route, choice=choice)
        assert reply.status == 200, reply.text
        assert json.loads(reply.text) == {"number": number, "outcome": outcome}
    picked = board_store.read(
        Path(config["store"]),
        board_store.ReadRequest(RUN, answered, consume=True, environment=ASKER),
    )
    assert picked["answer"]["choice"] == 3
    gone = send(config, answered, token="any", choice="1")
    assert json.loads(gone.text) == {"number": answered, "outcome": "gone"}
    again = send(config, removed, "remove")
    assert json.loads(again.text) == {"number": removed, "outcome": "removed"}
    fresh = ask(config)
    twice = send(config, fresh, choice=["1", "2"])
    assert twice.status == 400 and json.loads(twice.text)["number"] == fresh
    empty = send(config, fresh, choice="", note="  ")
    reason = "Choose an option or write an answer, then send again."
    assert empty.status == 400 and json.loads(empty.text) == {"number": fresh, "error": reason}
    assert state(config, fresh) == "open"
    assert json.loads(send(config, fresh, choice="1").text)["outcome"] == "stored"


def test_a_rank_with_a_repeated_option_is_refused_and_stays_open(config):
    ranked = ask(config, input={"type": "rank"})
    repeated = send(config, ranked, value=["1", "1", "2"])
    assert repeated.status == 400 and json.loads(repeated.text)["number"] == ranked
    assert "Each option can be chosen only once" in json.loads(repeated.text)["error"]
    assert state(config, ranked) == "open"


def test_an_answer_is_picked_up_with_its_choice_note_and_device(config, monkeypatch):
    config.update(operator_device_id="mac", operator_phone_device_id="phone")
    whois(monkeypatch, "phone")
    number = ask(config)
    reply = send(config, number, headers=PEER, choice="2", note="Thursday suits the queue.")
    assert reply.status == 200
    picked = board_store.read(
        Path(config["store"]), board_store.ReadRequest(RUN, number, consume=True, environment=ASKER)
    )["answer"]
    assert picked == {
        "choice": 2,
        "option": QUESTION["options"][1],
        "note": "Thursday suits the queue.",
        "source": "phone",
    }


@pytest.mark.parametrize(
    ("mac_pin", "device", "source"),
    [
        ("mac", "mac", "mac"),
        ("mac", "phone", "phone"),
        ("mac", "other", None),
        ("phone", "phone", None),
    ],
    ids=["mac-login", "phone", "other-device", "ambiguous-pins"],
)
def test_an_answer_records_the_pinned_device_it_came_from(
    config, monkeypatch, mac_pin, device, source
):
    config.update(operator_phone_device_id="phone", operator_device_id=mac_pin)
    whois(monkeypatch, device)
    number = ask(config)
    assert send(config, number, headers=PEER, choice="1").status == 200
    assert stored(config, number).get("source") == source


@pytest.mark.parametrize("addr", ["100.77.8.9", "fd7a:115c:a1e0::1234"])
def test_the_pinned_mac_is_resolved_again_at_each_request(config, monkeypatch, addr):
    config["operator_device_id"] = "this-mac"
    peer = {"X-Forwarded-For": addr}
    node = {"StableID": "this-mac", "Addresses": [f"{addr}/{128 if ':' in addr else 32}"]}

    def lookup(command, **kwargs):
        assert command == ["/usr/bin/tailscale", "whois", "--json", addr]
        return SimpleNamespace(stdout=json.dumps({"Node": node}).encode())

    monkeypatch.setattr(board_web.subprocess, "run", lookup)
    number = ask(config)
    assert questions(config, peer, caller={}).status == 200
    node["StableID"] = "other-mac"
    assert questions(config, peer, caller={}).status == 403
    assert send(config, number, headers=peer, caller={}, choice="1").status == 403
    node["StableID"] = "this-mac"
    addresses, node["Addresses"] = node["Addresses"], []
    assert send(config, number, headers=peer, caller={}, choice="1").status == 403
    assert state(config, number) == "open"
    node["Addresses"] = addresses
    assert send(config, number, headers=peer, caller={}, choice="1").status == 200
    answer = stored(config, number)
    assert answer["option"] == QUESTION["options"][0] and answer["source"] == "mac"


@pytest.mark.parametrize(
    "headers",
    [
        [],
        [("X-Forwarded-For", "100.77.8.9, 100.77.8.8")],
        [("X-Forwarded-For", "100.77.8.9")] * 2,
        [("X-Forwarded-For", "100.77.8.9"), (board_web.LOGIN_HEADER, "other@example.test")],
        [("X-Forwarded-For", "100.77.8.9"), ("Tailscale-Funnel-Request", "?1")],
        [(board_web.LOGIN_HEADER, OPERATOR), (board_web.LOGIN_HEADER, "x@example.test")],
    ],
    ids=["no-identity", "two-peers", "peer-twice", "other-login", "funnel", "two-logins"],
)
def test_ambiguous_or_public_identity_is_refused_without_a_lookup(config, monkeypatch, headers):
    config["operator_device_id"] = "this-mac"
    monkeypatch.setattr(
        board_web.subprocess, "run", lambda *a, **kw: pytest.fail("unexpected lookup")
    )
    ask(config)
    read = page(config, "GET", "/api/questions", [("Origin", IKARUS), *headers])
    assert read.status == 403 and QUESTION["title"] not in read.text


def test_an_unavailable_lookup_closes_the_mac_path_and_keeps_the_login(config, monkeypatch):
    def unavailable(*args, **kwargs):
        raise subprocess.TimeoutExpired("whois", 2)

    monkeypatch.setattr(board_web.subprocess, "run", unavailable)
    config["operator_device_id"] = "this-mac"
    assert questions(config, {"X-Forwarded-For": "100.77.8.9"}, caller={}).status == 403
    assert send(config, ask(config), choice="1").status == 200


@pytest.mark.parametrize(
    "headers,fields",
    [
        ({}, {"token": ""}),
        ({}, {"choice": "9"}),
        ({}, {"choice": "one"}),
        ({"Content-Type": "text/plain"}, {}),
        ({"Content-Type": "multipart/form-data; boundary=x"}, {}),
        ({"Content-Length": "1024"}, {"note": "An unfinished answer"}),
        ({"Content-Length": str(board_web.MAX_BODY + 1)}, {}),
        ({"Content-Length": "-1"}, {}),
        ({}, {"extra": "1", "more": "2", "fields": "3", "and": "4", "again": "5", "x": "6"}),
    ],
)
def test_a_malformed_send_is_refused_as_json_and_changes_nothing(config, headers, fields):
    number = ask(config)
    reply = send(config, number, headers=headers, **({"choice": "1"} | fields))
    assert reply.status == 400 and json.loads(reply.text)["number"] == number
    assert state(config, number) == "open"


def test_an_unreadable_body_says_the_board_could_not_read_it(config):
    number = ask(config)
    headers = {"Origin": IKARUS, **LOGIN, "Content-Type": FORM, "Content-Length": "6"}
    reply = page(config, "POST", f"/api/answer/{number}", headers, b"choice")
    error = {"number": number, "error": "the board could not read this form"}
    assert reply.status == 400 and json.loads(reply.text) == error
    assert state(config, number) == "open"


@pytest.mark.parametrize("method", ["PUT", "DELETE", "PATCH", "OPTIONS", "HEAD"])
def test_other_methods_are_refused(config, method):
    number = ask(config)
    reply = page(config, method, f"/api/answer/{number}", {**LOGIN, "Origin": IKARUS})
    assert reply.status == 501
    assert state(config, number) == "open"


def test_the_board_address_names_ikarus_and_shows_no_question(config):
    ask(config)
    reply = page(config, "GET", "/", LOGIN)
    assert reply.status == 200
    assert reply.text == f"Answer questions in Ikarus: {IKARUS}/\n"
    assert reply.headers["Content-Type"] == "text/plain; charset=utf-8"
    assert reply.headers["Content-Security-Policy"] == "default-src 'none'; frame-ancestors 'none'"
    assert reply.headers["Cache-Control"] == "no-store"
    assert reply.headers["X-Content-Type-Options"] == "nosniff"
    visitor = page(config, "GET", "/", {board_web.LOGIN_HEADER: "family@example.test"})
    assert visitor.status == 403 and visitor.text == "This board answers its operator only.\n"
    assert visitor.headers["Content-Type"] == "text/plain; charset=utf-8"


@pytest.mark.parametrize("route", ["answer", "remove"])
def test_an_old_board_form_with_its_current_token_stores_nothing(config, route):
    number = ask(config)
    body = urlencode({"token": token(Path(config["store"]), number), "choice": "1"}).encode()
    headers = {"Origin": ORIGIN, **LOGIN, "Content-Type": FORM, "Content-Length": len(body)}
    reply = page(config, "POST", f"/{route}/{number}", headers, body)
    assert reply.status == 404 and reply.text == "Not found.\n"
    assert "Access-Control-Allow-Origin" not in reply.headers
    assert state(config, number) == "open"


@pytest.mark.parametrize(
    "path", ["/?saved=1", "/answer/1", "/remove/1", "/board.sqlite", "/../etc/passwd", "/?debug=1"]
)
def test_every_other_board_address_is_not_found(config, path):
    """Only the operator learns which addresses exist, everyone else is refused first."""
    ask(config)
    assert page(config, "GET", path, LOGIN).text == "Not found.\n"
    for caller in ({}, {board_web.LOGIN_HEADER: "family@example.test"}):
        reply = page(config, "GET", path, caller)
        assert reply.status == 403 and reply.text == "This board answers its operator only.\n"
