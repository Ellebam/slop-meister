"""The decision board's two guarded Unix sockets and client call helper."""

from contextlib import suppress
from dataclasses import dataclass
import json
import os
from pathlib import Path
import pwd
import socket
import socketserver
import sqlite3
import struct
import sys
import threading

from . import store
from .web import Page

MAX_REQUEST = 16 * 1024
# Room for four 1 MiB screenshots as base64. Text keeps the MAX_REQUEST bound.
MAX_POST = 6 * 1024 * 1024
MAX_REPLY = 1024 * 1024
DEADLINE_SECONDS = 10
CLIENT_SECONDS = 15

AGENT = {
    "post": lambda path, owner, request: {
        "number": store.post(path, owner, (request.get("question"), request.get("plot", "")))
    },
    "read": lambda path, owner, request: store.read(
        path, store.ReadRequest(owner[0], request.get("number"), environment=owner[1])
    ),
    "take": lambda path, owner, request: store.read(
        path,
        store.ReadRequest(
            owner[0],
            request.get("number"),
            consume=True,
            expected=request.get("expect"),
            environment=owner[1],
        ),
    ),
    "remove": lambda path, owner, request: {
        "removed": store.remove(path, owner[0], request.get("number"), owner[1])
    },
    "withdraw": lambda path, owner, request: {
        "removed": store.withdraw(path, owner[0], request.get("number"), owner[1])
    },
    "list": lambda path, owner, request: {"questions": store.listing(path, *owner)},
}
# The notifier's two calls. No call on this socket stores an answer.
NOTIFIER = {
    "pending": lambda path, request: {"pending": store.pending(path)},
    "delivered": lambda path, request: {"delivered": store.delivered(path, request.get("number"))},
}


class Unreachable(ValueError):
    """The board did not answer. Over SSH a dropped session may still have stored a post."""


@dataclass(frozen=True)
class SocketSpec:
    path: str
    handler: type
    account: str


class Bounded(socketserver.StreamRequestHandler):
    """Close a connection that has not finished within one overall deadline."""

    def setup(self) -> None:
        super().setup()
        self._deadline = threading.Timer(DEADLINE_SECONDS, self._expire)
        self._deadline.daemon = True
        self._deadline.start()

    def _expire(self) -> None:
        with suppress(OSError):
            self.connection.shutdown(socket.SHUT_RDWR)

    def finish(self) -> None:
        self._deadline.cancel()
        with suppress(OSError):
            super().finish()


class PeerServer(socketserver.ThreadingUnixStreamServer):
    """Serve only connections whose kernel-reported peer is the one permitted account."""

    daemon_threads = True

    def __init__(self, spec: SocketSpec, settings: dict) -> None:
        self.uid = pwd.getpwnam(spec.account).pw_uid
        self.settings = settings
        if os.path.lexists(spec.path) and not Path(spec.path).is_socket():
            raise ValueError(f"{spec.path} is no socket, so start keeps it and stops")
        Path(spec.path).unlink(missing_ok=True)
        previous = os.umask(0o177)
        try:
            super().__init__(spec.path, spec.handler)
        finally:
            os.umask(previous)

    def verify_request(
        self, request: socket.socket | tuple[bytes, socket.socket], client_address: object
    ) -> bool:
        # A stream server only receives sockets, the pair type belongs to datagram servers.
        if not isinstance(request, socket.socket):
            return False
        peercred: object = getattr(socket, "SO_PEERCRED", None)
        if not isinstance(peercred, int):
            return False
        peer = request.getsockopt(socket.SOL_SOCKET, peercred, struct.calcsize("3i"))
        return struct.unpack("3i", peer)[1] == self.uid

    def handle_error(self, request: object, client_address: object) -> None:
        print(f"decision-board: request failed: {sys.exception()!r}", file=sys.stderr)


def _text_bytes(request: dict) -> int:
    """The request's size without a post's screenshots."""
    question = request.get("question")
    if request.get("op") == "post" and isinstance(question, dict):
        request = {**request, "question": {k: v for k, v in question.items() if k != "images"}}
    return len(json.dumps(request, ensure_ascii=False).encode()) + 1


def reply_to(settings: dict, line: bytes) -> dict:
    if len(line) > MAX_POST or not line.endswith(b"\n"):
        raise store.Refused("the request is oversized or incomplete")
    request = json.loads(line)
    if not isinstance(request, dict):
        raise store.Refused("the request must be one JSON object")
    if _text_bytes(request) > MAX_REQUEST:
        raise store.Refused("the request is oversized or incomplete")
    path = Path(settings["store"])
    operation = request.get("op")
    if operation in NOTIFIER:
        return NOTIFIER[operation](path, request)
    if operation not in AGENT:
        raise store.Refused("unknown board request")
    owner = store.address(request.get("run"), request.get("environment", ""))
    reply = AGENT[operation](path, owner, request)
    return {**reply, "url": settings["origin"] + "/"} if operation == "post" else reply


class AgentHandler(Bounded):
    def reply(self, line: bytes) -> dict:
        return reply_to(vars(self.server)["settings"], line)

    def handle(self) -> None:
        try:
            reply = self.reply(self.rfile.readline(MAX_POST + 1))
        except store.Refused as error:
            reply = {"error": str(error)}
        except (OSError, ValueError, sqlite3.Error) as error:
            # Only the error type, because its message can quote the question text.
            print(f"decision-board: agent request failed: {type(error).__name__}", file=sys.stderr)
            reply = {"error": "the board could not handle this request"}
        with suppress(OSError):
            self.wfile.write(json.dumps(reply, ensure_ascii=False).encode() + b"\n")


class WebHandler(Bounded, Page):
    pass


def serve(settings: dict) -> None:
    web = PeerServer(SocketSpec(settings["web_socket"], WebHandler, settings["web_user"]), settings)
    agent = PeerServer(
        SocketSpec(settings["agent_socket"], AgentHandler, settings["agent_user"]), settings
    )
    # Any account may connect here. The peer check above admits the agent account alone.
    os.chmod(settings["agent_socket"], 0o666)
    threading.Thread(target=agent.serve_forever, daemon=True).start()
    web.serve_forever()


def call(settings: dict, request: dict) -> dict:
    """Send one request to the agent socket and return its reply."""
    payload = json.dumps(request, ensure_ascii=False).encode() + b"\n"
    if len(payload) > MAX_POST:
        raise ValueError(f"the request exceeds {MAX_POST} bytes")
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as connection:
        connection.settimeout(CLIENT_SECONDS)
        try:
            connection.connect(settings["agent_socket"])
        except OSError as error:
            raise Unreachable(f"the decision board is unavailable: {error}") from None
        try:
            connection.sendall(payload)
            with connection.makefile("rb") as stream:
                line = stream.readline(MAX_REPLY + 1)
        except OSError as error:
            raise ValueError(f"the decision board did not answer: {error}") from None
    if not line.endswith(b"\n"):
        raise ValueError("the decision board refused this account or closed the connection")
    reply = json.loads(line)
    if type(reply) is not dict:
        raise ValueError("the decision board sent an invalid reply")
    if "error" in reply:
        raise ValueError(str(reply["error"]))
    return reply
