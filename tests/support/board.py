"""A stored question, board settings, the board's web handler in process and the real service."""

import base64
from collections.abc import Generator
from contextlib import closing, contextmanager
import http.client
import io
import json
import os
from pathlib import Path
import pwd
import re
import shlex
import socket
import socketserver
import sqlite3
import struct
import subprocess
import sys
import time
from types import SimpleNamespace
from typing import cast
from urllib.parse import urlencode
import zlib

import pytest

from slopmeister.session import board, hosts, remote_ssh
from slopmeister.session.decision_board import service as board_service
from slopmeister.session.decision_board import store as board_store
from slopmeister.session.decision_board import web as board_web
from tests.support.fakes import fake_binary

ROOT = Path(__file__).resolve().parents[2]
ENTRY = ROOT / "src/skills/board/scripts/board.py"
# The board role's launcher imports the deployed package by its directory, so the tests do the same.
LAUNCHER = f"""import sys
sys.path.insert(0, {str(ROOT / "slopmeister/session")!r})
from decision_board.cli import main
raise SystemExit(main(sys.argv[1:]))
"""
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
# A real 2x2 baseline JPEG from cjpeg, so a browser decodes it and the structure check passes.
CJPEG = base64.b64decode(
    "/9j/4AAQSkZJRgABAQAAAQABAAD/2wBDABALDA4MChAODQ4SERATGCgaGBYWGDEjJR0oOjM9PDkzODdASFxOQERX"
    "RTc4UG1RV19iZ2hnPk1xeXBkeFxlZ2P/2wBDARESEhgVGC8aGi9jQjhCY2NjY2NjY2NjY2NjY2NjY2NjY2NjY2Nj"
    "Y2NjY2NjY2NjY2NjY2NjY2NjY2NjY2NjY2P/wAARCAACAAIDASIAAhEBAxEB/8QAFQABAQAAAAAAAAAAAAAAAAAA"
    "AAX/xAAUEAEAAAAAAAAAAAAAAAAAAAAA/8QAFAEBAAAAAAAAAAAAAAAAAAAABf/EABQRAQAAAAAAAAAAAAAAAAAA"
    "AAD/2gAMAwEAAhEDEQA/AJIBQc//2Q=="
)
# With a comment segment over 255 bytes, as the long tables of a real screenshot are.
JPEG = CJPEG[:2] + b"\xff\xfe" + (2 + 300).to_bytes(2) + bytes(300) + CJPEG[2:]


def png(shade: int = 0, size: int = 8, total: int = 0) -> bytes:
    """A real PNG of one colour, so a browser can show it and the board's structure check passes.

    A total pads the file to that many bytes with an ancillary chunk, which browsers skip.
    """

    def chunk(kind: bytes, data: bytes) -> bytes:
        crc = struct.pack(">I", zlib.crc32(kind + data))
        return struct.pack(">I", len(data)) + kind + data + crc

    pixels = b"".join(b"\x00" + bytes([shade, 96, 160]) * size for _ in range(size))
    header = struct.pack(">IIBBBBB", size, size, 8, 2, 0, 0, 0)
    body = chunk(b"IHDR", header) + chunk(b"IDAT", zlib.compress(pixels))
    pad = total - 8 - len(body) - 24
    if total:
        body += chunk(b"paDd", bytes(pad))
    return b"\x89PNG\r\n\x1a\n" + body + chunk(b"IEND", b"")


def images(store: Path) -> list[tuple]:
    with closing(board_store.open_store(store)) as connection:
        return [
            tuple(row) for row in connection.execute("SELECT number, position, type FROM image")
        ]


_LOGIN = {board_web.LOGIN_HEADER: OPERATOR}


def place(home, board_host, own):
    """The hosts file with the board's machine, and this machine's own alias."""
    inventory = {"all": {"children": {"board": {"hosts": {board_host: {}}}}}}
    path = home / hosts.HOSTS
    path.parent.mkdir(parents=True, exist_ok=True)
    path.parent.chmod(0o700)
    path.parent.parent.chmod(0o700)
    path.write_text(json.dumps(inventory))
    path.chmod(0o600)
    (home / hosts.HOST_ALIAS).write_text(own + "\n")
    (home / hosts.HOST_ALIAS).chmod(0o600)


def settings(folder: Path, **changes: str) -> dict:
    base = {"store": str(folder / "board.sqlite"), "origin": ORIGIN, "operator": OPERATOR}
    return base | {"ikarus_origins": ORIGIN} | changes


def rows(store: Path) -> list[sqlite3.Row]:
    """Every stored question with its form token, read straight from the board's store."""
    with closing(board_store.open_store(store)) as connection:
        return connection.execute("SELECT * FROM question ORDER BY number DESC").fetchall()


def token(store: Path, number: int) -> str:
    return next(row["token"] for row in rows(store) if row["number"] == number)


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
    """Send one HTTP request to the board's web handler and return its status, headers and text.

    Headers are a mapping, or a list of pairs when one name must appear twice. Host defaults to
    localhost.
    """
    pairs = headers.items() if isinstance(headers, dict) else headers
    lines = [f"{method} {path} HTTP/1.1"]
    lines += [f"{name}: {value}" for name, value in pairs]
    if not any(line.lower().startswith("host:") for line in lines):
        lines.insert(1, "Host: localhost")
    wire = _Wire("\r\n".join(lines).encode() + b"\r\n\r\n" + body)
    # The handler only reads streams from its connection and settings from its server.
    server = cast(socketserver.BaseServer, SimpleNamespace(settings=config))
    board_web.Page(cast(socket.socket, wire), ("", 0), server)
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


def listed(config: dict) -> list[dict]:
    """The open questions as the real service gives them to the operator's Decisions page."""
    reply = proxy(config, "GET", "/api/questions", {"Origin": ORIGIN, **_LOGIN})
    assert reply.status == 200, reply.text
    return json.loads(reply.text)["questions"]


def sent(config: dict, route: str, number: int, fields: dict | list) -> dict:
    """One answer or removal through the real service's data route, and its JSON reply."""
    headers = {"Origin": ORIGIN, **_LOGIN, "Content-Type": FORM}
    reply = proxy(config, "POST", f"/api/{route}/{number}", headers, urlencode(fields).encode())
    return json.loads(reply.text) | {"status": reply.status}


@contextmanager
def service(folder: Path, **changes: str) -> Generator[dict]:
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
    launcher = folder / "decision-board"
    launcher.write_text(LAUNCHER)
    process = subprocess.Popen(
        [sys.executable, "-IB", str(launcher), "serve", "--config", str(path)]
    )
    try:
        deadline = time.monotonic() + START_SECONDS
        # serve publishes the agent socket permissions after both listen() calls.
        agent = Path(config["agent_socket"])
        while not agent.exists() or agent.stat().st_mode & 0o777 != 0o666:
            assert process.poll() is None, "the board service stopped during its start"
            assert time.monotonic() < deadline, "the board service did not open its sockets"
            time.sleep(0.05)
        yield config | {"path": str(path), "launcher": str(launcher)}
    finally:
        process.terminate()
        process.wait(timeout=START_SECONDS)


def command(
    config: dict, name: str, *arguments: str, stdin: str = ""
) -> subprocess.CompletedProcess:
    """One agent command through the skill's entry, as a session runs it."""
    line = [sys.executable, str(ENTRY), name, "--config", config["path"], *arguments]
    return subprocess.run(line, input=stdin, capture_output=True, text=True, timeout=30)


def fake_orca(folder: Path) -> Path:
    """An Orca stand-in that records each mail the service's own sender terminal sends."""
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
    return record


def notified(config: dict, record: Path) -> str:
    """Run the real notifier until the board has no pending notice, and return its Orca calls."""
    line = [sys.executable, "-IB", config["launcher"], "notify", "--config", config["path"]]
    notifier = subprocess.Popen(line)
    try:
        deadline = time.monotonic() + START_SECONDS
        while board_service.call(config, {"op": "pending"})["pending"]:
            assert time.monotonic() < deadline, "the notice was never delivered"
            time.sleep(0.05)
    finally:
        notifier.terminate()
        notifier.wait(timeout=START_SECONDS)
    return record.read_text()


@pytest.fixture
def mac(monkeypatch, tmp_path):
    """A workstation with a remote board, every ssh call recorded and none run."""
    monkeypatch.setattr(board, "HOST_CONFIG", tmp_path / "absent.json")
    monkeypatch.setattr(Path, "home", classmethod(lambda cls: tmp_path))
    remote_ssh.config_path(tmp_path).parent.mkdir(mode=0o700)
    remote_ssh.config_path(tmp_path).write_text("Host agent-host\n  HostName 192.0.2.1\n")
    remote_ssh.config_path(tmp_path).chmod(0o600)
    place(tmp_path, "agent-host", "workstation")
    calls, replies = [], []

    def run(command, **options):
        calls.append((command, json.loads(options["input"]), options["timeout"]))
        return SimpleNamespace(returncode=0, stdout=json.dumps(replies.pop(0)).encode())

    monkeypatch.setattr(board.subprocess, "run", run)
    return SimpleNamespace(home=tmp_path, calls=calls, replies=replies)


def stdin(monkeypatch, value):
    monkeypatch.setattr(sys, "stdin", io.TextIOWrapper(io.BytesIO(json.dumps(value).encode())))
