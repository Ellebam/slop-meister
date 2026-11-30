"""A scratch board in this process on 127.0.0.1 and a headless Chrome that reads it.

The store, the questions and the port are made up and owned by each test. The live board is never
touched. The operator check is answered by the login header and a stubbed Tailscale lookup.
"""

from http.server import ThreadingHTTPServer
import json
from pathlib import Path
import threading
from types import SimpleNamespace

import pytest

from slopmeister.session import board_service, board_store
from tests.native.board.chrome import Chrome, binary
from tests.support.board import OPERATOR, QUESTION, RUN, settings, token

PHONE = (390, 844)
DESKTOP = (1440, 900)
SIZES = pytest.mark.parametrize("size", [PHONE, DESKTOP], ids=["phone", "desktop"])
PEER = "192.0.2.3"


def stored(store, number):
    """The answer exactly as saved, including the press that a pickup hides."""
    row = next(row for row in board_store.board(store) if row["number"] == number)
    return None if row["answer"] is None else json.loads(row["answer"])


@pytest.fixture(scope="module")
def chrome():
    if binary() is None:
        pytest.skip("no Chrome on this machine")
    browser = Chrome()
    yield browser
    browser.close()


@pytest.fixture
def board(tmp_path, monkeypatch):
    server = ThreadingHTTPServer(("127.0.0.1", 0), board_service.Page)
    origin = f"http://127.0.0.1:{server.server_address[1]}"
    config = settings(
        tmp_path, origin=origin, operator_phone_device_id="phone", operator_device_id="mac"
    )
    server.settings = config
    node = {"Node": {"StableID": "phone", "Addresses": [f"{PEER}/32"]}}
    monkeypatch.setattr(
        board_service.subprocess,
        "run",
        lambda command, **kwargs: SimpleNamespace(stdout=json.dumps(node).encode()),
    )
    threading.Thread(target=server.serve_forever, daemon=True).start()
    store = Path(config["store"])
    yield SimpleNamespace(
        url=origin + "/",
        store=store,
        ask=lambda plot="", **changes: board_store.post(store, (RUN, ""), QUESTION | changes, plot),
        answer=lambda number: stored(store, number),
        token=lambda number: token(store, number),
    )
    server.shutdown()
    server.server_close()


@pytest.fixture
def show(chrome, board):
    """Open the board in a fresh tab of a size and colour scheme. Tabs close with the test."""
    tabs = []

    def open_board(size=PHONE, scheme="light", path=""):
        tab = chrome.tab(*size, scheme=scheme, mobile=size == PHONE)
        tabs.append(tab)
        tab.headers({board_service.LOGIN_HEADER: OPERATOR, "X-Forwarded-For": PEER})
        tab.goto(board.url + path)
        return tab

    yield open_board
    for tab in tabs:
        tab.close()
