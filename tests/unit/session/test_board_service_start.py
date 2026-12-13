"""The service starts only with two sockets, and a question reaches the board as UTF-8."""

import base64
import io
import json
import sys
from types import SimpleNamespace

import pytest

from slopmeister.session import board
from slopmeister.session.decision_board import cli
from slopmeister.session.decision_board import service as board_service
from slopmeister.session.decision_board import store as board_store
from tests.support.board import QUESTION, RUN, png, settings
from tests.unit.session import test_board_client as client
from tests.unit.session.test_board_client import LISTED

# The same Mac with the pinned alias and Grove settings as the client tests.
mac = client.mac


def test_one_socket_for_the_page_and_the_agent_never_starts(tmp_path, monkeypatch, capsys):
    """Bug: the agent listener replaced the page's socket, so the board ran without its page."""
    config = tmp_path / "board.json"
    socket_path = str(tmp_path / "board.sock")
    values = {key: "x" for key in cli.SERVICE_KEYS} | {
        "web_socket": socket_path,
        "agent_socket": str(tmp_path / "." / "board.sock"),
    }
    config.write_text(json.dumps(values))
    config.chmod(0o600)
    monkeypatch.setattr(board_service, "serve", lambda settings: pytest.fail("the board started"))
    assert cli.main(["serve", "--config", str(config)]) == 1
    assert "one socket" in capsys.readouterr().err


def test_question_in_another_script_reaches_the_remote_board_as_utf8(mac, monkeypatch, capsys):
    """Bug: ASCII escapes tripled a question in Chinese past the byte limit its text keeps."""
    question = json.dumps(QUESTION | {"context": "決" * 3000}, ensure_ascii=False).encode()
    monkeypatch.setattr(sys, "stdin", io.TextIOWrapper(io.BytesIO(question)))
    sent, replies = [], [LISTED, {"number": 7, "url": "https://board.example.test:8445/"}]

    def run(command, **options):
        sent.append(options["input"])
        return SimpleNamespace(returncode=0, stdout=json.dumps(replies.pop(0)).encode())

    monkeypatch.setattr(board.subprocess, "run", run)
    assert board.main(["post", "--run", RUN]) == 0
    capsys.readouterr()
    assert "決".encode() in sent[-1] and len(sent[-1]) < board_service.MAX_REQUEST


def _line(request):
    return json.dumps(request, ensure_ascii=False).encode() + b"\n"


def test_only_screenshots_may_take_a_request_past_the_text_limit(tmp_path):
    """Four 1 MiB screenshots fit one post, and the text of any request keeps its 16 KiB bound."""
    config = settings(tmp_path)
    shots = [base64.b64encode(png(shade, total=1024 * 1024)).decode() for shade in range(4)]
    post = {"op": "post", "run": RUN, "question": QUESTION | {"images": shots}}
    assert len(_line(post)) > 5 * 1024 * 1024
    assert set(board_service.reply_to(config, _line(post))) == {"number", "url"}
    padded = {"op": "list", "run": RUN, "pad": "x" * board_service.MAX_REQUEST}
    # Each field stays inside its own limit, so only the request bound refuses this text.
    text = {"context": "決" * 4000, "recommendation": "決" * 1000, "options": ["決" * 300] * 6}
    long_text = {**post, "question": QUESTION | text | {"images": shots[:1]}}
    for request in (padded, long_text):
        with pytest.raises(board_store.Refused, match="oversized"):
            board_service.reply_to(config, _line(request))
    with pytest.raises(board_store.Refused, match="oversized"):
        board_service.reply_to(config, b"x" * (board_service.MAX_POST + 1) + b"\n")


def test_peer_server_verify_request_fails_closed_without_so_peercred(monkeypatch):
    """Bug: Darwin lacks socket.SO_PEERCRED, so verify_request must fail closed cleanly."""
    import socket
    from unittest.mock import Mock

    server = object.__new__(board_service.PeerServer)
    server.uid = 1000
    monkeypatch.delattr(board_service.socket, "SO_PEERCRED", raising=False)
    assert server.verify_request(Mock(spec=socket.socket), None) is False
