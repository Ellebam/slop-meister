"""Both clients use the same local Board wire. Simulate storage before a lost reply."""

import json
import os
from pathlib import Path
import socketserver
import subprocess
import sys
import tempfile
import threading

QUESTION = {"title": "Ready?", "options": ["Yes", "No"]}
ROW = dict(QUESTION, context="", recommendation="", state="open", number=19)
RECEIPT = {"number": 19, "url": "http://127.0.0.1:8447"}


class Board(socketserver.StreamRequestHandler):
    def handle(self):
        request = json.loads(self.rfile.readline())
        calls.append(request)
        op = request["op"]
        if op == "post" and lost and len(calls) == 1:
            return
        response = {
            "post": RECEIPT,
            "list": {"questions": listing},
            "read": dict(ROW, state="answered", answer={"choice": 1, "option": "Yes", "note": ""}),
            "take": dict(ROW, state="answered", answer={"choice": 1, "option": "Yes", "note": ""}),
            "remove": {"removed": 19},
            "withdraw": {"removed": 19},
        }[op]
        self.wfile.write(json.dumps(response).encode() + b"\n")


def drive(cmd, action):
    calls.clear()
    proc = subprocess.run(
        [*cmd, *action.split(), "--run", "run_abcdef", "--environment", "test", "--board", "local"],
        input=json.dumps(QUESTION).encode(),
        timeout=10,
        capture_output=True,
        env={"HOME": root, "XDG_STATE_HOME": root, "PATH": os.environ["PATH"]},
    )
    assert proc.stdout, (proc.returncode, proc.stderr)
    output = json.loads(proc.stdout)
    return proc.returncode, output.get("result", output), calls.copy()


with tempfile.TemporaryDirectory(dir="/tmp") as root:
    path = Path(root) / "slopmeister/board/agent.sock"
    path.parent.mkdir(parents=True, mode=0o700)
    calls, lost, listing = [], False, [ROW]
    with socketserver.UnixStreamServer(str(path), Board) as board:
        threading.Thread(target=board.serve_forever, daemon=True).start()
        rust = [sys.argv[1], "--json", "board"]
        for action in [
            "post",
            "list",
            "pickup --number 19",
            "pickup --number 19 --once",
            "withdraw --number 19",
        ]:
            python = drive([sys.executable, "-m", "slopmeister.session.board"], action)
            assert python[0] == 0 and python[2], python
            actual = drive(rust, action)
            assert actual == python, (actual, python)
        # A manager posts first and keeps the receipt even when the worker notification fails.
        qfile = Path(root) / "question"
        qfile.write_text(json.dumps(QUESTION))
        env = dict(
            HOME=root,
            XDG_STATE_HOME=root,
            PATH=os.environ["PATH"],
            TEST_CALLS=str(Path(root) / "calls"),
            PLOT_SESSION_ORCA=str(Path("fixtures/session/orca").resolve()),
        )

        def ask(cmd):
            calls.clear()
            proc = subprocess.run(
                [
                    *cmd,
                    "bot-ask-board",
                    "--host",
                    "local",
                    "--to",
                    "term_demo",
                    "--run",
                    "bot:Demo",
                    "--board",
                    "local",
                    "--question-json",
                    str(qfile),
                    "--worker-subject",
                    "uncertain",
                    "--note-key",
                    "demo",
                    "--note-file",
                    root + "/notes",
                ],
                env=env,
                timeout=10,
                capture_output=True,
            )
            assert proc.returncode == 1 and calls and proc.stdout, proc.stderr
            output = json.loads(proc.stdout)
            receipt = output.get("result", output)
            assert (
                receipt["sent"] == "unknown" and receipt["number"] == 19 and receipt["note_updated"]
            )
            return (
                receipt,
                calls.copy(),
                Path(root, "notes").read_text(),
                Path(root, "calls").read_text().splitlines()[-1],
            )

        assert ask([sys.executable, "-m", "slopmeister.session.comm"]) == ask(
            [sys.argv[1], "--json", "mail"]
        )
        lost = True
        code, result, requests = drive(rust, "post")
        assert code == 0 and result == dict(RECEIPT, board="local")
        assert [r["op"] for r in requests] == ["post", "list", "post"]
        assert requests[0] == requests[2] and all(
            r["environment"] == "test" and r["run"] == "run_abcdef" for r in requests
        )
        for rows in ([], [ROW, dict(ROW, number=20)], [dict(ROW, title="Other")]):
            listing = rows
            code, result, requests = drive(rust, "post")
            assert code == 1 and result["error"] == "uncertain_mutation", result
            assert [r["op"] for r in requests] == ["post", "list"]
        board.shutdown()
