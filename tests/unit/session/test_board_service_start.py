"""The service starts only with two sockets, and a question reaches the board as UTF-8."""

import io
import json
import sys
from types import SimpleNamespace

import pytest

from slopmeister.session import board
from slopmeister.session.decision_board import cli
from slopmeister.session.decision_board import service as board_service
from tests.support.board import QUESTION, RUN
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
