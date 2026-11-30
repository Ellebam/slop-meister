"""The real service carries a question to the operator and back. Each socket admits one account."""

from concurrent.futures import ThreadPoolExecutor
from contextlib import closing
import http.client
import json
import os
from pathlib import Path
import pwd
import re
import shlex
import socket
import sqlite3
import subprocess
import sys
import tempfile
import threading
import time
from urllib.parse import urlencode

import pytest

from slopmeister.install import snapshot
from slopmeister.install.entries import entry_text
from slopmeister.session import board, board_service, board_store
from tests.support.board import ENTRY, FORM, OPERATOR, ORIGIN, QUESTION, ROOT, RUN, proxy, service
from tests.support.fakes import fake_binary

pytestmark = [
    pytest.mark.xdist_group("board-service"),
    pytest.mark.skipif(sys.platform != "linux", reason="the board checks Linux peer credentials"),
]
LOGIN = {board_service.LOGIN_HEADER: OPERATOR}
WAIT_SECONDS = 10


@pytest.fixture
def folder():
    # A short root keeps both socket paths under the Unix socket limit.
    with tempfile.TemporaryDirectory(prefix="board-", dir=Path("/tmp").resolve()) as name:
        yield Path(name)


def command(config, name, *arguments, stdin=""):
    """One agent command through the skill's entry, as a session runs it."""
    line = [sys.executable, str(ENTRY), name, "--config", config["path"], *arguments]
    return subprocess.run(line, input=stdin, capture_output=True, text=True, timeout=30)


def raw(config, data, finish=False):
    """Send bytes to the agent socket and return the one reply line."""
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as connection:
        connection.settimeout(WAIT_SECONDS)
        connection.connect(config["agent_socket"])
        connection.sendall(data)
        if finish:
            connection.shutdown(socket.SHUT_WR)
        return json.loads(connection.makefile("rb").readline())


def notified(config, record):
    """Run the real notifier until the board has no pending notice, and return its Orca calls."""
    notifier = subprocess.Popen([sys.executable, str(ENTRY), "notify", "--config", config["path"]])
    try:
        deadline = time.monotonic() + WAIT_SECONDS
        while board_service.call(config, {"op": "pending"})["pending"]:
            assert time.monotonic() < deadline, "the notice was never delivered"
            time.sleep(0.05)
    finally:
        notifier.terminate()
        notifier.wait(timeout=WAIT_SECONDS)
    return record.read_text()


def answered(config, number, **fields):
    """Submit the board's own form for one question, as the operator's browser does."""
    shown = proxy(config, "GET", "/", LOGIN)
    assert shown.status == 200 and QUESTION["title"] in shown.text
    form = re.search(r'name="token" value="([^"]+)"', shown.text)[1]
    sent = {**LOGIN, "Origin": ORIGIN, "Content-Type": FORM}
    body = urlencode({"token": form} | fields).encode()
    return proxy(config, "POST", f"/answer/{number}", sent, body).status


def test_question_reaches_the_operator_and_its_answer_returns_to_the_asking_run(folder):
    record = folder / "orca-calls"
    # Only the terminal created by the service receives a sender identity.
    fake_binary(
        folder,
        "orca",
        f"""if [ "$1 $2" = "terminal create" ]; then
    while [ "$1" != --command ]; do shift; done
    ORCA_TERMINAL_HANDLE=term_board /bin/sh -c "$2" </dev/null >/dev/null 2>&1 &
    echo '{{"ok":true,"result":{{"terminal":{{"handle":"term_board"}}}}}}'
else
    test "$ORCA_TERMINAL_HANDLE" = term_board || exit 1
    printf '%s\\n' "$@" >> {shlex.quote(str(record))}
    echo '{{"ok":true,"result":{{"messageId":"msg_1"}}}}'
fi""",
    )
    with service(folder) as config:
        posted = command(config, "post", "--run", RUN, stdin=json.dumps(QUESTION))
        assert json.loads(posted.stdout) == {"number": 1, "url": ORIGIN + "/"}, posted.stderr
        early = command(config, "pickup", "--run", RUN, "--number", "1")
        assert early.returncode == 1 and "question 1 has no answer yet" in early.stderr

        assert answered(config, 1, choice="2", note="only on weekdays") == 303
        mail = notified(config, record)
        assert f"run:{RUN}" in mail and "question 1 has an answer" in mail
        assert "Good morning" not in mail and "only on weekdays" not in mail
        withdrawn = command(config, "withdraw", "--run", RUN, "--number", "1")
        assert withdrawn.returncode == 1, withdrawn.stdout
        assert "question 1 has an answer, run pickup for it instead" in withdrawn.stderr

        picked = command(config, "pickup", "--run", RUN, "--number", "1")
        answer = {"choice": 2, "option": "Good morning", "note": "only on weekdays"}
        assert json.loads(picked.stdout)["answer"] == answer, picked.stderr
        again = command(config, "pickup", "--run", RUN, "--number", "1")
        assert again.returncode == 1 and "no question 1 for this Run" in again.stderr
        assert json.loads(command(config, "list", "--run", RUN).stdout) == {"questions": []}
        assert "No open questions." in proxy(config, "GET", "/", LOGIN).text


def test_saved_answer_redirects_to_the_next_question_and_a_refusal_stays_on_its_card(folder):
    with service(folder) as config:
        for title in ("First made-up question", "Second made-up question"):
            posted = command(
                config, "post", "--run", RUN, stdin=json.dumps(QUESTION | {"title": title})
            )
            assert posted.returncode == 0, posted.stderr
        shown = proxy(config, "GET", "/", LOGIN).text
        forms = re.findall(r'name="token" value="([^"]+)"', shown)
        sent = {**LOGIN, "Origin": ORIGIN, "Content-Type": FORM}
        refused = proxy(
            config, "POST", "/answer/2", sent, urlencode({"token": forms[0], "note": ""}).encode()
        )
        assert refused.status == 400 and "was not saved" in refused.text
        assert "Choose an option or write an answer" in refused.text
        assert refused.text.count('id="q2"') == 1 and refused.text.count('id="q1"') == 1
        stored = proxy(
            config,
            "POST",
            "/answer/2",
            sent,
            urlencode({"token": forms[0], "choice": "1"}).encode(),
        )
        assert stored.status == 303 and stored.headers["Location"] == "/?saved=2#saved"
        after = proxy(config, "GET", stored.headers["Location"].split("#")[0], LOGIN)
        assert after.status == 200 and "Answer to 2 saved" in after.text
        assert after.text.index("Answer to 2 saved") < after.text.index('id="q1"')
        assert proxy(config, "GET", "/?saved=2&x=1", LOGIN).status == 404
        assert "Answer to 9 saved" not in proxy(config, "GET", "/?saved=9", LOGIN).text


def test_once_pickup_delivers_to_one_of_two_readers(folder):
    with service(folder) as config:
        posted = command(config, "post", "--run", RUN, stdin=json.dumps(QUESTION))
        number = json.loads(posted.stdout)["number"]
        args = ("pickup", "--run", RUN, "--number", str(number), "--once")
        early = command(config, *args)
        assert early.returncode == 1 and "has no answer yet" in early.stderr
        assert answered(config, number, choice="2", note="Only this time") == 303
        with ThreadPoolExecutor(max_workers=2) as pool:
            attempts = [pool.submit(command, config, *args) for _ in range(2)]
        received, missing = sorted((task.result() for task in attempts), key=lambda p: p.returncode)
        assert received.returncode == 0 and json.loads(received.stdout)["answer"]["choice"] == 2
        assert missing.returncode == 1 and "no question 1 for this Run" in missing.stderr
        assert missing.stdout == ""


def test_single_use_pickup_reserves_the_answer_before_reading(folder, monkeypatch):
    with service(folder) as config:
        posted = command(config, "post", "--run", RUN, stdin=json.dumps(QUESTION))
        number = json.loads(posted.stdout)["number"]
        assert answered(config, number, choice="1") == 303
        path = Path(config["store"])
        owned = board_store._owned
        blocked = []
        with closing(sqlite3.connect(path, timeout=0)) as contender:

            def read_under_lock(store, run, question):
                with pytest.raises(sqlite3.OperationalError) as refusal:
                    contender.execute("BEGIN IMMEDIATE")
                blocked.append(refusal.value.sqlite_errorcode)
                return owned(store, run, question)

            monkeypatch.setattr(board_store, "_owned", read_under_lock)
            assert board_store.read(path, (RUN, ""), number, consume=True)["answer"]["choice"] == 1
            assert blocked == [sqlite3.SQLITE_BUSY]
            contender.execute("BEGIN IMMEDIATE")
            contender.rollback()


@pytest.mark.skipif(os.getuid() == 0, reason="root is the account these sockets must refuse")
def test_each_socket_refuses_every_account_but_its_own(folder):
    with service(folder, web_user="root") as config:
        assert board_service.call(config, {"op": "list", "run": RUN}) == {"questions": []}
        with pytest.raises((http.client.HTTPException, OSError)):
            proxy(config, "GET", "/", LOGIN)
        assert os.stat(config["web_socket"]).st_mode & 0o777 == 0o600
        assert os.stat(config["agent_socket"]).st_mode & 0o777 == 0o666
    with service(folder, agent_user="root") as config:
        assert proxy(config, "GET", "/", LOGIN).status == 200
        # The refusal reads as a closed or a reset connection, by which side is faster.
        with pytest.raises(ValueError, match="refused this account|board is unavailable"):
            board_service.call(config, {"op": "list", "run": RUN})


def test_question_in_another_script_within_the_limits_is_posted(folder):
    """Bug: ASCII escapes tripled 3,000 Chinese characters past the 16 KiB request limit."""
    with service(folder) as config:
        question = QUESTION | {"context": "決" * 3000}
        number = board_service.call(config, {"op": "post", "run": RUN, "question": question})
        [shown] = board_service.call(config, {"op": "list", "run": RUN})["questions"]
        assert shown["context"] == question["context"] and number


def test_refused_request_bytes_stay_out_of_the_service_journal(folder, capfd):
    """Bug: the logged decoding error carried the question text into the journal."""
    with service(folder) as config:
        request = b'{"op": "post", "question": {"title": "Private release plan \xff"}}\n'
        assert "error" in raw(config, request)
        logged = capfd.readouterr().err
        assert "UnicodeDecodeError" in logged and "Private release plan" not in logged


def test_agent_socket_has_no_call_that_stores_an_answer_and_survives_bad_requests(folder):
    with service(folder) as config:
        number = board_service.call(config, {"op": "post", "run": RUN, "question": QUESTION})
        forged = {"run": RUN, "number": 1, "choice": 1, "note": "yes", "answer": {"choice": 1}}
        for operation in ("answer", "submit", "set", "update"):
            assert raw(config, json.dumps({"op": operation} | forged).encode() + b"\n") == {
                "error": "unknown board request"
            }
        unbounded = raw(config, b"x" * (board_service.MAX_REQUEST + 1))
        unfinished = raw(config, b'{"op": "list", "run": "' + RUN.encode(), finish=True)
        assert unbounded == unfinished == {"error": "the request is oversized or incomplete"}
        assert "error" in raw(config, b"[]\n") and "error" in raw(config, b"not json\n")
        assert "error" in raw(
            config, json.dumps({"op": "list", "run": "run_../x"}).encode() + b"\n"
        )
        [question] = board_service.call(config, {"op": "list", "run": RUN})["questions"]
        assert question["number"] == number["number"] and question["state"] == "open"
        assert "answer" not in question and "token" not in question


def test_start_replaces_only_an_earlier_socket(folder):
    """Bug: a socket path set to the store removed every question and answer at start."""
    account = pwd.getpwuid(os.getuid()).pw_name
    earlier = folder / "earlier.sock"
    with socket.socket(socket.AF_UNIX) as stale:
        stale.bind(str(earlier))
    board_service.PeerServer(str(earlier), board_service.AgentHandler, account, {}).server_close()
    store = folder / "s.sqlite"
    store.write_text("questions")
    with pytest.raises(ValueError, match="is no socket"):
        board_service.PeerServer(str(store), board_service.AgentHandler, account, {})
    assert store.read_text() == "questions"


@pytest.mark.parametrize(
    "handler,start",
    [
        (board_service.AgentHandler, b'{"op": "list"'),
        (board_service.WebHandler, b"GET / HTTP/1.1\r\n"),
    ],
    ids=["agent", "web"],
)
def test_connection_that_never_finishes_its_request_is_closed(folder, monkeypatch, handler, start):
    monkeypatch.setattr(board_service, "DEADLINE_SECONDS", 0.2)
    path = str(folder / "slow.sock")
    account = pwd.getpwuid(os.getuid()).pw_name
    server = board_service.PeerServer(path, handler, account, {"store": str(folder / "s.sqlite")})
    threading.Thread(target=server.serve_forever, daemon=True).start()
    try:
        with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as connection:
            connection.settimeout(WAIT_SECONDS)
            connection.connect(path)
            connection.sendall(start)
            began = time.monotonic()
            while connection.recv(4096):
                pass
            assert time.monotonic() - began < 5
    finally:
        server.shutdown()
        server.server_close()


@pytest.mark.parametrize("matching", [False, True], ids=["wrong-sender", "sender-exit"])
def test_service_fails_if_its_sender_has_the_wrong_identity_or_exits(folder, monkeypatch, matching):
    """systemd must replace a lost sender and must never accept another pane as that sender."""
    accepted = []
    threads = []

    def launch(orca, entry, config, channel):
        def terminal():
            with socket.socket(socket.AF_UNIX) as connection:
                connection.connect(channel)
                connection.sendall(b"term_own\n" if matching else b"term_other\n")
                accepted.append(connection.recv(1))

        thread = threading.Thread(target=terminal)
        threads.append(thread)
        thread.start()
        return "term_own"

    monkeypatch.setattr(board, "_launch_sender", launch)
    monkeypatch.delenv("NOTIFY_SOCKET", raising=False)
    reason = "sender disconnected" if matching else "wrong Orca sender terminal"
    with pytest.raises((OSError, ValueError), match=reason):
        board.notify({"orca": "fixture"}, ENTRY, folder / "board.json")
    threads[0].join(timeout=WAIT_SECONDS)
    assert accepted == ([b"1"] if matching else [b""])


def test_delivered_plot_appears_on_the_operator_card(folder):
    state = folder / "slopmeister-config"
    bound = snapshot.write(ROOT, state)
    saved = state / "state.json"
    plot = "orchard-integration-platform-operations"
    saved.write_text(json.dumps({"plot": plot}))
    saved.chmod(0o600)
    entry = folder / "board.py"
    entry.write_text(entry_text("slopmeister.session.board", bound))
    with service(folder) as config:
        result = subprocess.run(
            [sys.executable, str(entry), "post", "--config", config["path"], "--run", RUN],
            input=json.dumps(QUESTION),
            capture_output=True,
            text=True,
            check=True,
        )
        assert json.loads(result.stdout)["number"] == 1
        shown = proxy(config, "GET", "/", LOGIN)
        assert shown.status == 200 and plot in shown.text


@pytest.mark.parametrize(
    "definition,fields,expected",
    [
        ({"type": "multiple"}, [("value", "3"), ("value", "1")], [1, 3]),
        ({"type": "rank"}, [("value", "2"), ("value", "3"), ("value", "1")], [2, 3, 1]),
        ({"type": "number", "min": -5, "max": 5}, [("value", "-3"), ("use", "yes")], -3),
        (
            {"type": "range", "min": 0, "max": 10},
            [("value", "2"), ("value", "7"), ("use", "yes")],
            [2, 7],
        ),
        ({"type": "number", "min": 0, "max": 10}, [("value", "5")], None),
    ],
)
def test_rich_answer_returns_to_asking_command(folder, definition, fields, expected):
    question = QUESTION | {"input": definition, "table": {"headers": ["Cost"], "rows": [["<low>"]]}}
    if definition["type"] in {"number", "range"}:
        question.pop("options")
    with service(folder) as config:
        result = command(config, "post", "--run", RUN, stdin=json.dumps(question))
        assert result.returncode == 0, result.stderr
        shown = proxy(config, "GET", "/", LOGIN)
        assert "<td>&lt;low&gt;</td>" in shown.text
        token = re.search(r'name="token" value="([^"]+)"', shown.text)[1]
        sent = {**LOGIN, "Origin": ORIGIN, "Content-Type": FORM}
        data = urlencode([("token", token), ("note", "my note"), *fields]).encode()
        assert proxy(config, "POST", "/answer/1", sent, data).status == 303
        assert "my note" in proxy(config, "GET", "/", LOGIN).text
        picked = command(config, "pickup", "--run", RUN, "--number", "1")
        assert json.loads(picked.stdout)["answer"] == {
            "type": definition["type"],
            "value": expected,
            "note": "my note",
        }
