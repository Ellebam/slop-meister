"""The local board runs from the skill entry on one machine, with no Tailscale on its PATH."""

from collections.abc import Iterator
from contextlib import closing
import http.client
import json
import os
from pathlib import Path
import shutil
import socket
import subprocess
import sys
import tempfile
from types import SimpleNamespace
from urllib.parse import urlencode

import pytest

from tests.support.board import ENTRY, FORM, QUESTION, RUN, token


@pytest.fixture
def board(tmp_path) -> Iterator[SimpleNamespace]:
    """The task entry with a local board setting, a free port and a PATH without tailscale."""
    with closing(socket.socket()) as probe:
        probe.bind(("127.0.0.1", 0))
        port = probe.getsockname()[1]
    setting = Path.home() / ".config/slopmeister/board.json"
    setting.parent.mkdir(parents=True)
    setting.write_text(json.dumps({"mode": "local", "port": port}))
    setting.chmod(0o600)
    (tmp_path / "bin").mkdir()
    # A short state path keeps the agent socket under the Unix socket path limit on macOS.
    state = Path(tempfile.mkdtemp(prefix="sb.", dir="/tmp"))
    env = os.environ | {"PATH": str(tmp_path / "bin"), "XDG_STATE_HOME": str(state)}

    def entry(*arguments: str, stdin: str = "", code: int = 0) -> dict | str:
        line = [sys.executable, str(ENTRY), *arguments]
        done = subprocess.run(
            line, env=env, input=stdin, capture_output=True, text=True, timeout=30
        )
        assert done.returncode == code, done.stderr
        return json.loads(done.stdout) if code == 0 else done.stderr

    try:
        yield SimpleNamespace(entry=entry, port=port, folder=state / "slopmeister/board")
    finally:
        stopped = entry("stop")
        shutil.rmtree(state)
    assert stopped == {"board": "local", "running": False}


def test_tracer_local_board_takes_a_question_and_its_answer_without_tailscale(board):
    origin = f"http://127.0.0.1:{board.port}"
    assert board.entry("start") == {"board": "local", "url": origin + "/", "running": True}
    assert board.folder.stat().st_mode & 0o777 == 0o700
    assert (board.folder / "agent.sock").stat().st_mode & 0o777 == 0o600
    # A wildcard bind would answer 127.0.0.2 too, and every other address of this machine.
    with pytest.raises(OSError):
        socket.create_connection(("127.0.0.2", board.port), timeout=2).close()
    # Buttons stay off without the actions setting, so the agent learns it at once and asks in chat.
    push = {"kind": "push", "target": {"directory": "/work/repo", "branch": "t", "head": "a" * 40}}
    action = json.dumps({"title": "Push?", "actions": [push]})
    assert "action buttons are off" in board.entry("post", "--run", RUN, stdin=action, code=1)
    posted = board.entry("post", "--run", RUN, stdin=json.dumps(QUESTION))
    assert posted["board"] == "local"
    number = posted["number"]
    body = urlencode({"token": token(board.folder / "board.sqlite3", number), "choice": "3"})
    connection = http.client.HTTPConnection("127.0.0.1", board.port, timeout=10)
    connection.request(
        "POST", f"/api/answer/{number}", body, {"Origin": origin, "Content-Type": FORM}
    )
    assert connection.getresponse().status == 200
    connection.close()
    picked = board.entry("pickup", "--board", "local", "--run", RUN, "--number", str(number))
    assert picked["answer"]["choice"] == 3 and picked["answer"]["source"] == "local"
