"""A stored question, board settings, the operator page in process and the real service."""

from collections.abc import Iterator
from contextlib import contextmanager
import http.client
import io
import json
import os
from pathlib import Path
import pwd
import re
import socket
import subprocess
import sys
import time
from types import SimpleNamespace

from slopmeister.session import board_service, board_store

ROOT = Path(__file__).resolve().parents[2]
ENTRY = ROOT / "src/skills/board/scripts/board.py"
START_SECONDS = 10
RUN = "run_aaaaaa01"
OTHER_RUN = "run_bbbbbb02"
OPERATOR = "operator@example.test"
ORIGIN = "https://board.example.test:8445"
QUESTION = {
    "title": "Which greeting goes into the fixture?",
    "context": "The fixture holds one line.",
    "recommendation": "Hello, because the test already expects it.",
    "options": ["Hello", "Good morning", "No greeting"],
}
FORM = "application/x-www-form-urlencoded"


def settings(folder: Path, **changes: str) -> dict:
    return {"store": str(folder / "board.sqlite"), "origin": ORIGIN, "operator": OPERATOR} | changes


def token(store: Path, number: int) -> str:
    return next(row["token"] for row in board_store.board(store) if row["number"] == number)


class _Wire:
    """The two streams a request handler asks its connection for."""

    def __init__(self, request: bytes) -> None:
        self.request = request
        self.reply = io.BytesIO()

    def makefile(self, mode: str, *args: object) -> io.BytesIO:
        return io.BytesIO(self.request)

    def sendall(self, data: bytes) -> None:
        self.reply.write(data)


def page(
    config: dict, method: str, path: str, headers: dict | list, body: bytes = b""
) -> SimpleNamespace:
    """Send one HTTP request to the operator page and return its status, headers and text.

    Headers are a mapping, or a list of pairs when one name must appear twice.
    """
    pairs = headers.items() if isinstance(headers, dict) else headers
    lines = [f"{method} {path} HTTP/1.1", "Host: localhost"]
    lines += [f"{name}: {value}" for name, value in pairs]
    wire = _Wire("\r\n".join(lines).encode() + b"\r\n\r\n" + body)
    board_service.Page(wire, ("", 0), SimpleNamespace(settings=config))
    head, _, text = wire.reply.getvalue().decode().partition("\r\n\r\n")
    status, *rows = head.split("\r\n")
    fields = dict(re.split(r":\s*", row, maxsplit=1) for row in rows)
    return SimpleNamespace(status=int(status.split()[1]), headers=fields, text=text)


class _SocketConnection(http.client.HTTPConnection):
    def __init__(self, path: str) -> None:
        super().__init__("localhost", timeout=10)
        self.path = path

    def connect(self) -> None:
        self.sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.sock.settimeout(self.timeout)
        self.sock.connect(self.path)


def proxy(
    config: dict, method: str, path: str, headers: dict, body: bytes = b""
) -> SimpleNamespace:
    """One request to the web socket, as Tailscale Serve forwards it with its own Host."""
    connection = _SocketConnection(config["web_socket"])
    try:
        connection.request(method, path, body=body, headers=headers)
        reply = connection.getresponse()
        return SimpleNamespace(
            status=reply.status, headers=dict(reply.getheaders()), text=reply.read().decode()
        )
    finally:
        connection.close()


@contextmanager
def service(folder: Path, **changes: str) -> Iterator[dict]:
    """Run the real board service from the skill entry until both sockets accept connections."""
    account = pwd.getpwuid(os.getuid()).pw_name
    config = settings(
        folder,
        web_socket=str(folder / "web.sock"),
        agent_socket=str(folder / "agent.sock"),
        web_user=account,
        agent_user=account,
        orca=str(folder / "orca"),
    )
    config |= changes
    path = folder / "board.json"
    path.write_text(json.dumps(config))
    path.chmod(0o600)
    sockets = [Path(config[name]) for name in ("web_socket", "agent_socket")]
    for leftover in sockets:
        # A socket file of an earlier service in this folder would end the wait too early.
        leftover.unlink(missing_ok=True)
    process = subprocess.Popen([sys.executable, str(ENTRY), "serve", "--config", str(path)])
    try:
        deadline = time.monotonic() + START_SECONDS
        # serve publishes the agent socket permissions after both listen() calls.
        agent = Path(config["agent_socket"])
        while not agent.exists() or agent.stat().st_mode & 0o777 != 0o666:
            assert process.poll() is None, "the board service stopped during its start"
            assert time.monotonic() < deadline, "the board service did not open its sockets"
            time.sleep(0.05)
        yield config | {"path": str(path)}
    finally:
        process.terminate()
        process.wait(timeout=START_SECONDS)
