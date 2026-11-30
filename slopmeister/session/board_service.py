"""The decision board's two guarded Unix sockets and its notifier, see docs/board.md."""

from contextlib import redirect_stderr, suppress
from http.server import BaseHTTPRequestHandler
from ipaddress import ip_address
import json
import os
from pathlib import Path
import pwd
import re
import select
import socket
import socketserver
import sqlite3
import struct
import subprocess
import sys
import threading
import time
from urllib.parse import parse_qs

from slopmeister.session import board_store, board_style, board_web

MAX_BODY = 16 * 1024
ANSWER = re.compile(r"/answer/([1-9][0-9]{0,8})")
LOGIN_HEADER = "Tailscale-User-Login"

MAX_REQUEST = 16 * 1024
MAX_REPLY = 1024 * 1024
DEADLINE_SECONDS = 10
CLIENT_SECONDS = 15
ORCA_SECONDS = 30
NOTIFY_SECONDS = 3
RETRY_SECONDS = 300
AGENT = {
    "post": lambda store, owner, request: {
        "number": board_store.post(store, owner, request.get("question"), request.get("plot", ""))
    },
    "read": lambda store, owner, request: board_store.read(store, owner, request.get("number")),
    "take": lambda store, owner, request: board_store.read(
        store, owner, request.get("number"), consume=True, expected=request.get("expect")
    ),
    "remove": lambda store, owner, request: {
        "removed": board_store.remove(store, owner, request.get("number"))
    },
    "withdraw": lambda store, owner, request: {
        "removed": board_store.withdraw(store, owner, request.get("number"))
    },
    "list": lambda store, owner, request: {"questions": board_store.listing(store, owner)},
}
# The notifier's two calls. No call on this socket stores an answer.
NOTIFIER = {
    "pending": lambda store, request: {"pending": board_store.pending(store)},
    "delivered": lambda store, request: {
        "delivered": board_store.delivered(store, request.get("number"))
    },
}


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

    def __init__(self, path: str, handler: type, account: str, settings: dict) -> None:
        self.uid = pwd.getpwnam(account).pw_uid
        self.settings = settings
        if os.path.lexists(path) and not Path(path).is_socket():
            raise ValueError(f"{path} is no socket, so start keeps it and stops")
        Path(path).unlink(missing_ok=True)
        previous = os.umask(0o177)
        try:
            super().__init__(path, handler)
        finally:
            os.umask(previous)

    def verify_request(self, request: socket.socket, client_address: object) -> bool:
        peer = request.getsockopt(socket.SOL_SOCKET, socket.SO_PEERCRED, struct.calcsize("3i"))
        return struct.unpack("3i", peer)[1] == self.uid

    def handle_error(self, request: object, client_address: object) -> None:
        print(f"decision-board: request failed: {sys.exception()!r}", file=sys.stderr)


def _reply(settings: dict, line: bytes) -> dict:
    if len(line) > MAX_REQUEST or not line.endswith(b"\n"):
        raise board_store.Refused("the request is oversized or incomplete")
    request = json.loads(line)
    if not isinstance(request, dict):
        raise board_store.Refused("the request must be one JSON object")
    store = Path(settings["store"])
    operation = request.get("op")
    if operation in NOTIFIER:
        return NOTIFIER[operation](store, request)
    if operation not in AGENT:
        raise board_store.Refused("unknown board request")
    owner = board_store.address(request.get("run"), request.get("environment", ""))
    reply = AGENT[operation](store, owner, request)
    return {**reply, "url": settings["origin"] + "/"} if operation == "post" else reply


class AgentHandler(Bounded):
    def handle(self) -> None:
        try:
            reply = _reply(self.server.settings, self.rfile.readline(MAX_REQUEST + 1))
        except board_store.Refused as error:
            reply = {"error": str(error)}
        except (OSError, ValueError, sqlite3.Error) as error:
            # A decoding error carries the request bytes, so the journal gets only the error type.
            print(f"decision-board: agent request failed: {type(error).__name__}", file=sys.stderr)
            reply = {"error": "the board could not handle this request"}
        with suppress(OSError):
            self.wfile.write(json.dumps(reply, ensure_ascii=False).encode() + b"\n")


class Page(BaseHTTPRequestHandler):
    """Serve the private board through its peer-checked Unix socket."""

    server_version = "decision-board"
    sys_version = ""

    def log_message(self, format: str, *args: object) -> None:
        """Keep the request log empty. A Unix socket peer has no address to record."""

    def _send(self, status: int, page: str, location: str = "") -> None:
        body = page.encode()
        self.send_response(status)
        for name, value in board_style.HEADERS.items():
            self.send_header(name, value)
        if location:
            self.send_header("Location", location)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def _device_id(self) -> str | None:
        """Resolve Serve's peer at this request, even after IP reassignment."""
        peers = self.headers.get_all("X-Forwarded-For") or []
        if len(peers) != 1:
            return None
        try:
            address = ip_address(peers[0])
            result = subprocess.run(
                ["/usr/bin/tailscale", "whois", "--json", str(address)],
                capture_output=True,
                check=True,
                timeout=2,
            )
            node = json.loads(result.stdout)["Node"]
            addresses = node["Addresses"]
            if isinstance(addresses, list) and f"{address}/{address.max_prefixlen}" in addresses:
                stable_id = node["StableID"]
                return stable_id if isinstance(stable_id, str) else None
        except ValueError, KeyError, TypeError, OSError, subprocess.SubprocessError:
            pass
        return None

    def _operator(self) -> bool:
        logins = self.headers.get_all(LOGIN_HEADER) or []
        settings = self.server.settings
        if "Tailscale-Funnel-Request" not in self.headers:
            if len(logins) == 1 and logins[0].strip().lower() == settings["operator"].lower():
                return True
            mac = settings.get("operator_device_id")
            if not logins and mac and self._device_id() == mac:
                return True
        self._send(
            403, board_web.document("Refused", "<p>This board answers its operator only.</p>")
        )
        return False

    def do_GET(self) -> None:
        if not self._operator():
            return
        saved = board_web.saved_number(self.path)
        if saved is False:
            self._send(404, board_web.message("Not found", "The board has one page."))
            return
        rows = board_store.board(Path(self.server.settings["store"]))
        self._send(200, board_web.board(rows, saved))

    def _fields(self) -> dict[str, list[str]]:
        length = self.headers.get("Content-Length", "")
        kind = self.headers.get("Content-Type", "").partition(";")[0].strip().lower()
        if not length.isdigit() or int(length) > MAX_BODY:
            raise board_store.Refused("The answer is too large.")
        if kind != "application/x-www-form-urlencoded":
            raise board_store.Refused("The board accepts its own form only.")
        expected = int(length)
        body = self.rfile.read(expected)
        if len(body) != expected:
            raise board_store.Refused("The answer was incomplete. Please send it again.")
        return parse_qs(
            body.decode("utf-8"),
            keep_blank_values=True,
            max_num_fields=board_store.MAX_OPTIONS + 2,
            errors="strict",
            strict_parsing=True,
        )

    def _not_saved(self, number: int, reason: str, fields: dict) -> tuple[int, str, str]:
        """The board page with the reason beside the question's controls and its draft kept."""
        rows = board_store.board(Path(self.server.settings["store"]))
        if any(row["number"] == number and row["answer"] is None for row in rows):
            return 400, board_web.board(rows, error=(number, reason), draft=fields), ""
        return 400, board_web.message("Not saved", reason), ""

    def _submit(self, number: int) -> tuple[int, str, str]:
        """Store one answer. Returns the status, the page and the redirect target."""
        fields: dict[str, list[str]] = {}
        try:
            fields = self._fields()
            tokens = fields.pop("token", [])
            if len(tokens) != 1:
                raise board_store.Refused("the form needs its question token")
            settings = self.server.settings
            mac = settings.get("operator_device_id")
            phone = settings.get("operator_phone_device_id")
            source = None
            if mac != phone:
                # Without a login, _operator has already matched the Mac on this POST.
                device = self._device_id() if self.headers.get(LOGIN_HEADER) else mac
                if device:
                    source = {mac: "mac", phone: "phone"}.get(device)
            outcome = board_store.answer(
                Path(settings["store"]), number, tokens[0], fields, source=source
            )
        except board_store.Refused as error:
            return self._not_saved(number, str(error), fields)
        if outcome == "stored":
            return 303, "", f"/?saved={number}#saved"
        if outcome == "taken":
            text = f"Question {number} already has an answer. The first answer stays."
            return 409, board_web.message("Already answered", text), ""
        text = f"Question {number} is gone. Its agent withdrew it or picked up the answer."
        return 404, board_web.message("Gone", text), ""

    def do_POST(self) -> None:
        if not self._operator():
            return
        match = ANSWER.fullmatch(self.path)
        # Tailscale Serve replaces the Host, so the browser's Origin names the board.
        if not match or self.headers.get("Origin") != self.server.settings["origin"]:
            self._send(403, board_web.message("Refused", "This form did not come from the board."))
            return
        try:
            status, page, location = self._submit(int(match[1]))
        except ValueError:
            status, page, location = (
                400,
                board_web.message("Not saved", "The board could not read this form."),
                "",
            )
        self._send(status, page, location=location)


class WebHandler(Bounded, Page):
    pass


def serve(settings: dict) -> None:
    web = PeerServer(settings["web_socket"], WebHandler, settings["web_user"], settings)
    agent = PeerServer(settings["agent_socket"], AgentHandler, settings["agent_user"], settings)
    # Any account may connect here. The peer check above admits the agent account alone.
    os.chmod(settings["agent_socket"], 0o666)
    threading.Thread(target=agent.serve_forever, daemon=True).start()
    web.serve_forever()


def call(settings: dict, request: dict) -> dict:
    """Send one request to the agent socket and return its reply."""
    # Raw UTF-8 keeps a question in another script within the byte limit its characters allow.
    payload = json.dumps(request, ensure_ascii=False).encode() + b"\n"
    if len(payload) > MAX_REQUEST:
        raise ValueError(f"the request exceeds {MAX_REQUEST} bytes")
    try:
        with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as connection:
            connection.settimeout(CLIENT_SECONDS)
            connection.connect(settings["agent_socket"])
            connection.sendall(payload)
            with connection.makefile("rb") as stream:
                line = stream.readline(MAX_REPLY + 1)
    except OSError as error:
        raise ValueError(f"the decision board is unavailable: {error}") from None
    if not line.endswith(b"\n"):
        raise ValueError("the decision board refused this account or closed the connection")
    reply = json.loads(line)
    if not isinstance(reply, dict):
        raise ValueError("the decision board sent an invalid reply")
    if "error" in reply:
        raise ValueError(str(reply["error"]))
    return reply


def notice(orca: str, item: dict) -> list[str]:
    """The Orca mail that names an answered question by number, never its answer."""
    run, environment = board_store.address(item.get("run"), item.get("environment"))
    number = int(item["number"])
    target, route, kind = f"run:{run}", [], []
    if run.startswith("bot:"):
        # Orca refuses untyped bot mail, and a status mail runs as a bot turn with no reply.
        target, kind = run, ["--type", "status"]
        route = ["--on", environment] if environment else []
    elif environment:
        # Paired mail addresses the current coordinator on its own server.
        shown = _orca(
            [
                orca,
                "orchestration",
                "run-show",
                "--environment",
                environment,
                "--id",
                run,
                "--full",
                "--json",
            ]
        )
        record = shown.get("run")
        if not isinstance(record, dict) or record.get("id") != run or record.get("legacy") != 0:
            raise ValueError("the asking Run is unavailable")
        target = record.get("coordinator_handle")
        if not isinstance(target, str) or not re.fullmatch(r"term_[A-Za-z0-9_-]{1,128}", target):
            raise ValueError("the asking Run has no terminal coordinator")
        route = ["--on", environment]
    body = (
        f"Question {number} on the decision board has an answer. Pick it up by its number"
        " with the board skill. This notice is information and carries no answer."
    )
    subject = f"Decision board: question {number} has an answer"
    send = [orca, "orchestration", "send", *route, "--to", target, *kind]
    return [*send, "--subject", subject, "--body", body, "--json"]


def _orca(command: list[str]) -> dict:
    result = subprocess.run(command, capture_output=True, timeout=ORCA_SECONDS)
    response = json.loads(result.stdout)
    if (
        result.returncode
        or not isinstance(response, dict)
        or response.get("ok") is not True
        or not isinstance(response.get("result"), dict)
    ):
        raise ValueError("Orca refused the request")
    return response["result"]


def send_notice(orca: str, item: dict) -> bool:
    try:
        receipt = _orca(notice(orca, item)).get("messageId")
        return isinstance(receipt, str) and bool(re.fullmatch(r"msg_[A-Za-z0-9_-]{1,128}", receipt))
    except OSError, ValueError, subprocess.SubprocessError:
        return False


def notify_once(settings: dict, retry_at: dict[int, float], lifetime: socket.socket) -> None:
    for item in call(settings, {"op": "pending"})["pending"]:
        if select.select([lifetime], [], [], 0)[0]:
            return
        number = int(item["number"])
        if retry_at.get(number, 0) > time.monotonic():
            continue
        if send_notice(settings["orca"], item):
            call(settings, {"op": "delivered", "number": number})
            retry_at.pop(number, None)
        else:
            retry_at[number] = time.monotonic() + RETRY_SECONDS
            print(f"decision-board: notice for question {number} failed", file=sys.stderr)


def _notify_pending(settings: dict, connection: socket.socket) -> None:
    retry_at: dict[int, float] = {}
    with connection.makefile("w") as journal, redirect_stderr(journal):
        journal.reconfigure(line_buffering=True)
        while True:
            try:
                notify_once(settings, retry_at, connection)
            except (KeyError, TypeError, ValueError) as error:
                print(f"decision-board: notifier round failed: {error}", file=sys.stderr)
            if select.select([connection], [], [], NOTIFY_SECONDS)[0]:
                return
