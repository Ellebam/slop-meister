"""The notifier mails the asking Run a question number, never an answer, and waits after failure."""

import socket

import pytest

from slopmeister.session.decision_board import notice as board_notice
from slopmeister.session.decision_board import service as board_service
from tests.support.board import RUN

ORCA = "/usr/bin/orca-example"


@pytest.mark.parametrize(
    "environment,route", [("", []), ("mac", ["--on", "mac"])], ids=["local", "paired"]
)
def test_notice_addresses_the_asking_run_by_its_stored_route(environment, route, monkeypatch):
    def lookup(command):
        assert command == [
            ORCA,
            "orchestration",
            "run-show",
            "--environment",
            "mac",
            "--id",
            RUN,
            "--full",
            "--json",
        ]
        return {"run": {"id": RUN, "legacy": 0, "coordinator_handle": "term_recipient"}}

    monkeypatch.setattr(board_notice, "_orca", lookup)
    target = "term_recipient" if environment else f"run:{RUN}"
    command = board_notice.notice(ORCA, {"number": 12, "run": RUN, "environment": environment})
    assert command[: 3 + len(route) + 2] == [
        ORCA, "orchestration", "send", *route, "--to", target
    ]  # fmt: skip
    subject = command[command.index("--subject") + 1]
    body = command[command.index("--body") + 1]
    assert subject == "Decision board: question 12 has an answer"
    assert "Question 12" in body and "carries no answer" in body
    assert command[-1] == "--json"


@pytest.mark.parametrize(
    "environment,route", [("", []), ("mac", ["--on", "mac"])], ids=["local", "paired"]
)
def test_notice_mails_a_bot_by_its_address_without_a_run_lookup(environment, route, monkeypatch):
    """Orca refuses untyped bot mail, and a status mail runs as a bot turn with no reply."""
    monkeypatch.setattr(board_notice, "_orca", lambda command: pytest.fail("looked up a Run"))
    command = board_notice.notice(
        ORCA, {"number": 7, "run": "bot:Bobbin", "environment": environment}
    )
    assert command[: 3 + len(route) + 4] == [
        ORCA, "orchestration", "send", *route, "--to", "bot:Bobbin", "--type", "status"
    ]  # fmt: skip


@pytest.mark.parametrize(
    "item",
    [
        {"number": 1, "run": "run_aaaaaa01 --to run:run_bbbbbb02", "environment": ""},
        {"number": 1, "run": RUN, "environment": "--body"},
        {"number": "1; reboot", "run": RUN, "environment": ""},
    ],
)
def test_notice_refuses_a_stored_value_that_would_add_an_argument(item):
    with pytest.raises(ValueError):
        board_notice.notice(ORCA, item)


def test_failed_notice_keeps_the_answer_pending_and_waits_before_the_next_try(monkeypatch):
    """A dead Run must not be mailed every round, and its answer stays for pickup by number."""
    clock, sends, requests = [1000.0], [], []
    outcomes = [False, True]
    pending = [{"number": 5, "run": RUN, "environment": ""}]

    def call(settings, request):
        requests.append(request)
        return {"pending": list(pending)} if request["op"] == "pending" else {"delivered": 5}

    def sent(orca, item):
        sends.append(item)
        return outcomes.pop(0)

    monkeypatch.setattr(board_service, "call", call)
    monkeypatch.setattr(board_notice, "send_notice", sent)
    monkeypatch.setattr(board_notice.time, "monotonic", lambda: clock[0])
    retry_at: dict[int, float] = {}
    settings = {"orca": ORCA}

    lifetime, peer = socket.socketpair()
    with lifetime, peer:
        board_notice.notify_once(settings, retry_at, lifetime)
        assert len(sends) == 1 and {"op": "delivered", "number": 5} not in requests
        clock[0] += board_notice.RETRY_SECONDS - 1
        board_notice.notify_once(settings, retry_at, lifetime)
        assert len(sends) == 1, "the notice was sent again inside the waiting time"
        clock[0] += 2
        board_notice.notify_once(settings, retry_at, lifetime)
        assert len(sends) == 2 and requests[-1] == {"op": "delivered", "number": 5}
        assert retry_at == {}


@pytest.mark.parametrize(
    "run",
    [
        {"id": RUN, "coordinator_handle": None, "legacy": 0},
        {"id": "run_other", "coordinator_handle": "term_other", "legacy": 0},
    ],
)
def test_paired_notice_fails_without_sending_to_an_unverified_recipient(monkeypatch, run):
    calls = []

    def lookup(command):
        calls.append(command)
        return {"run": run}

    monkeypatch.setattr(board_notice, "_orca", lookup)
    assert not board_notice.send_notice(ORCA, {"number": 2, "run": RUN, "environment": "mac"})
    assert len(calls) == 1 and calls[0][2] == "run-show"


def test_failed_delivery_reaches_the_service_journal_before_retry(monkeypatch):
    """The unit stays active after a send failure, so its journal must report it during the wait."""
    sender, supervisor = socket.socketpair()
    with sender, supervisor:
        supervisor.setblocking(False)
        pending = {"number": 5, "run": RUN, "environment": ""}
        monkeypatch.setattr(board_service, "call", lambda *_: {"pending": [pending]})
        monkeypatch.setattr(board_notice, "send_notice", lambda *_: False)

        def wait(readable, writable, exceptional, timeout):
            if timeout == 0:
                return [], [], []
            assert supervisor.recv(1024) == b"decision-board: notice for question 5 failed\n"
            return readable, [], []

        monkeypatch.setattr(board_notice.select, "select", wait)
        board_notice.notify_pending({"orca": ORCA}, sender)
