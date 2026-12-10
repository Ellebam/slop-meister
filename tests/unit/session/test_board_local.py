"""The local board answers only this machine's operator and needs no Tailscale."""

import base64
import hashlib
import json
from pathlib import Path
import re
from urllib.parse import urlencode

import pytest

from slopmeister.session.decision_board import local, local_page
from slopmeister.session.decision_board import store as board_store
from slopmeister.session.decision_board import web as board_web
from tests.support.board import FORM, QUESTION, RUN, page, token

OWN = "http://127.0.0.1:8447"
HOST = ("Host", "127.0.0.1:8447")
IKARUS = "http://127.0.0.1:5173"


@pytest.fixture
def config(tmp_path, monkeypatch):
    """Local board settings in a fresh state directory, every Tailscale call a test failure."""
    monkeypatch.setenv("XDG_STATE_HOME", str(tmp_path))
    config = local.settings({"ikarus_origins": IKARUS})
    Path(config["store"]).parent.mkdir(parents=True)

    def no_tailscale(*args, **kwargs):
        raise AssertionError("the local board called Tailscale")

    monkeypatch.setattr(board_web.subprocess, "run", no_tailscale)
    return config


def ask(config, **changes):
    return board_store.post(Path(config["store"]), (RUN, ""), (QUESTION | changes, ""))


def send(config, number, headers, **fields):
    store = Path(config["store"])
    body = urlencode({"token": token(store, number)} | fields).encode()
    sent = [*headers, ("Content-Type", FORM), ("Content-Length", str(len(body)))]
    return page(config, "POST", f"/api/answer/{number}", sent, body)


def answer(config, number):
    read = board_store.read(Path(config["store"]), board_store.ReadRequest(RUN, number))
    return read["answer"]


@pytest.mark.parametrize("origin", [OWN, IKARUS])
def test_tracer_local_answer_is_stored_with_the_local_source(config, origin):
    number = ask(config)
    reply = send(config, number, [HOST, ("Origin", origin)], choice="2")
    assert reply.status == 200, reply.text
    assert reply.headers["Access-Control-Allow-Origin"] == origin
    assert answer(config, number)["choice"] == 2
    assert answer(config, number)["source"] == "local"


@pytest.mark.parametrize(
    "headers",
    [
        [HOST],
        [HOST, ("Origin", "http://evil.example.test")],
        [HOST, ("Origin", "null")],
        [HOST, ("Origin", OWN), ("Origin", OWN)],
        [("Host", "localhost:8447"), ("Origin", OWN)],
        [("Host", "board.example.test"), ("Origin", OWN)],
        [HOST, HOST, ("Origin", OWN)],
    ],
    ids=["no-origin", "foreign", "null", "two-origins", "localhost", "rebound", "two-hosts"],
)
def test_any_other_caller_is_refused_and_stores_nothing(config, headers):
    """DNS rebinding and other browser pages reach 127.0.0.1 too, docs/board.md."""
    number = ask(config)
    reply = send(config, number, headers, choice="1")
    assert reply.status == 403
    assert json.loads(reply.text) == {"error": "this board answers this machine's operator only"}
    assert "Access-Control-Allow-Origin" not in reply.headers
    assert answer(config, number) is None
    listed = page(config, "GET", "/api/questions", headers)
    assert listed.status == (200 if headers == [HOST] else 403)


def test_page_read_without_origin_gets_no_cross_origin_grant(config):
    ask(config)
    reply = page(config, "GET", "/api/questions", [HOST])
    assert reply.status == 200 and "Access-Control-Allow-Origin" not in reply.headers
    assert json.loads(reply.text)["device"] == "local"


def test_built_in_page_runs_only_its_own_hashed_script(config):
    reply = page(config, "GET", "/", [HOST])
    assert reply.status == 200 and reply.text == local_page.BODY
    [script] = re.findall(r"<script>(.*?)</script>", reply.text, re.S)
    digest = base64.b64encode(hashlib.sha256(script.encode()).digest()).decode()
    policy = reply.headers["Content-Security-Policy"]
    assert f"script-src 'sha256-{digest}'" in policy and "connect-src 'self'" in policy
    assert "innerHTML" not in script
    assert page(config, "GET", "/", [("Host", "localhost:8447")]).status == 403


def test_action_buttons_stay_off_unless_the_setting_turns_them_on(config):
    number = ask(config)
    refused = send(config, number, [HOST, ("Origin", OWN)], action="1")
    assert refused.status == 400 and "action buttons are off" in refused.text
    assert answer(config, number) is None


def test_a_local_press_approves_its_action_when_the_setting_turns_buttons_on(config):
    config["actions"] = True
    push = {
        "kind": "push",
        "target": {"directory": "/work/repo", "remote": "git@example.test:o/r.git", "branch": "t"}
        | {"head": "a" * 40},
    }
    number = board_store.post(
        Path(config["store"]), (RUN, ""), ({"title": "Push?", "actions": [push]}, "")
    )
    assert send(config, number, [HOST, ("Origin", OWN)], action="1").status == 200
    request = board_store.ReadRequest(RUN, number, consume=True, expected=push | {"text": ""})
    matched = board_store.read(Path(config["store"]), request)["answer"]["matched"]
    assert matched["kind"] == "push" and matched["target"] == push["target"]


MERGE = {
    "kind": "merge",
    "target": {"forge": "github", "repository": "github.com/o/r", "pull_request": 7}
    | {"branch": "main", "head": "a" * 40, "base": "b" * 40},
}
PUSH = {
    "kind": "push",
    "target": {"directory": "/work/repo", "remote": "git@example.test:o/r.git", "branch": "t"}
    | {"head": "a" * 40},
}


def test_a_local_merge_press_is_refused_and_stores_nothing(config):
    """Any process of this account can press a local button, so a merge needs the phone or Mac."""
    config["actions"] = True
    question = {"title": "Merge?", "actions": [MERGE]}
    number = board_store.post(Path(config["store"]), (RUN, ""), (question, ""))
    refused = send(config, number, [HOST, ("Origin", OWN)], action="1")
    assert refused.status == 400 and "phone or Mac" in refused.text
    assert answer(config, number) is None


def test_a_local_approve_all_with_a_merge_is_refused_and_its_push_still_counts(config):
    """Bug: Ikarus shows "Approved all" for a local press whose merge pickup then refuses."""
    config["actions"] = True
    question = {"title": "Push and merge?", "actions": [PUSH, MERGE], "approve_all": True}
    number = board_store.post(Path(config["store"]), (RUN, ""), (question, ""))
    assert send(config, number, [HOST, ("Origin", OWN)], action="all").status == 400
    assert send(config, number, [HOST, ("Origin", OWN)], action="1").status == 200
    fresh = [PUSH | {"text": ""}, MERGE | {"text": ""}]
    request = board_store.ReadRequest(RUN, number, consume=True, expected=fresh)
    taken = board_store.read(Path(config["store"]), request)["answer"]
    assert [found["kind"] for found in taken["matched"]] == ["push"]


@pytest.mark.parametrize(
    "text",
    [
        '{"mode": "tailnet"}',
        '{"port": 80}',
        '{"port": "8447"}',
        '{"actions": "yes"}',
        '{"unknown": 1}',
        "[]",
    ],
)
def test_board_setting_with_a_wrong_value_is_refused(tmp_path, text):
    path = tmp_path / "board.json"
    path.write_text(text)
    path.chmod(0o600)
    with pytest.raises(ValueError, match="board setting"):
        local.load(path)


def test_board_setting_another_account_could_change_is_refused(tmp_path):
    path = tmp_path / "board.json"
    path.write_text('{"mode": "local"}')
    path.chmod(0o620)
    with pytest.raises(ValueError, match="board setting"):
        local.load(path)
    assert local.load(tmp_path / "absent.json") == {}


def test_a_linked_board_setting_or_state_directory_is_refused(tmp_path):
    """A link could point the setting or the socket at a file another account controls."""
    real = tmp_path / "real.json"
    real.write_text('{"mode": "local"}')
    real.chmod(0o600)
    (tmp_path / "board.json").symlink_to(real)
    with pytest.raises(OSError):
        local.load(tmp_path / "board.json")
    (tmp_path / "real").mkdir(mode=0o700)
    (tmp_path / "board").symlink_to(tmp_path / "real")
    with pytest.raises(ValueError, match="mode 0700"):
        local._private(tmp_path / "board")


def test_a_state_directory_other_accounts_can_read_is_refused(tmp_path):
    folder = tmp_path / "board"
    folder.mkdir()
    folder.chmod(0o755)
    with pytest.raises(ValueError, match="mode 0700"):
        local._private(folder)
