"""The real service takes the operator's removal through its data route and tells the session."""

import json
from pathlib import Path
import sys
import tempfile

import pytest

from slopmeister.session.decision_board import service as board_service
from slopmeister.session.decision_board import store as board_store
from tests.support.board import (
    QUESTION,
    RUN,
    command,
    fake_orca,
    listed,
    notified,
    sent,
    service,
)

pytestmark = [
    pytest.mark.xdist_group("board-service"),
    pytest.mark.skipif(sys.platform != "linux", reason="the board checks Linux peer credentials"),
]


@pytest.fixture
def folder():
    # A short root keeps both socket paths under the Unix socket limit.
    with tempfile.TemporaryDirectory(prefix="board-", dir=Path("/tmp").resolve()) as name:
        yield Path(name)


def removed(config, number):
    """Remove one question as the operator's Decisions page does, and return its token."""
    form = next(item["token"] for item in listed(config) if item["number"] == number)
    reply = sent(config, "remove", number, {"token": form})
    assert reply == {"number": number, "outcome": "stored", "status": 200}
    return form


def test_operator_removal_frees_a_slot_of_the_full_board(folder):
    with service(folder) as config:
        for n in range(board_store.MAX_QUESTIONS):
            question = QUESTION | {"title": f"Question {n}"}
            board_service.call(config, {"op": "post", "run": RUN, "question": question})
        full = command(config, "post", "--run", RUN, stdin=json.dumps(QUESTION))
        assert full.returncode == 1 and "the board is full" in full.stderr
        removed(config, 1)
        after = [item["number"] for item in listed(config)]
        assert 1 not in after and len(after) == board_store.MAX_QUESTIONS - 1
        posted = command(config, "post", "--run", RUN, stdin=json.dumps(QUESTION))
        assert posted.returncode == 0, posted.stderr


def test_asking_session_is_told_of_the_removal_and_drops_the_question(folder):
    record = fake_orca(folder)
    with service(folder) as config:
        command(config, "post", "--run", RUN, stdin=json.dumps(QUESTION))
        form = removed(config, 1)
        late = sent(config, "answer", 1, {"token": form, "choice": "1"})
        assert late == {"number": 1, "outcome": "removed", "status": 200}
        mail = notified(config, record)
        assert f"run:{RUN}" in mail and "question 1 was removed by the operator" in mail
        states = json.loads(command(config, "list", "--run", RUN).stdout)["questions"]
        assert [item["state"] for item in states] == ["removed"]
        picked = command(config, "pickup", "--board", "remote", "--run", RUN, "--number", "1")
        assert picked.returncode == 1 and picked.stdout == ""
        assert "question 1 was removed from the board by the operator, drop it" in picked.stderr
        again = command(config, "pickup", "--board", "remote", "--run", RUN, "--number", "1")
        assert again.returncode == 1 and "no question 1 for this Run" in again.stderr
