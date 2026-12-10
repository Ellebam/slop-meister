"""The local board: one machine, loopback only, no Tailscale and no notifier, see docs/board.md."""

from http.server import ThreadingHTTPServer
import json
import os
from pathlib import Path
import pwd
import socket
import stat
import subprocess
import sys
import threading
import time

from . import service, store

DEFAULT_PORT = 8447
SETTING = Path(".config", "slopmeister", "board.json")
MODES = ("remote", "local")
# Each key of board.json and the one type its value may have.
TYPES = {"mode": str, "port": int, "actions": bool, "ikarus_origins": str}
MAX_SETTING_BYTES = 4096
START_SECONDS = 10
POLL_SECONDS = 0.1


def load(path: Path | None = None) -> dict:
    """The board.json setting, or {} without the file. Refuse an unsafe or malformed file."""
    path = path or Path.home() / SETTING
    try:
        descriptor = os.open(path, os.O_RDONLY | os.O_NONBLOCK | os.O_NOFOLLOW)
    except FileNotFoundError:
        return {}
    with os.fdopen(descriptor, "rb") as stream:
        info = os.fstat(stream.fileno())
        mine = info.st_uid in (0, os.getuid())
        if not stat.S_ISREG(info.st_mode) or not mine or info.st_mode & 0o022:
            raise ValueError(f"unsafe board setting {path}")
        data = stream.read(MAX_SETTING_BYTES + 1)
    value = json.loads(data) if len(data) <= MAX_SETTING_BYTES else None
    valid = isinstance(value, dict) and all(
        key in TYPES and type(item) is TYPES[key] for key, item in value.items()
    )
    if (
        not valid
        or value.get("mode", "local") not in MODES
        or not 1024 <= value.get("port", DEFAULT_PORT) <= 65535
    ):
        raise ValueError(f"invalid board setting {path}, see docs/board.md")
    return value


def settings(board: dict) -> dict:
    """The local board's service settings, its files under the user's state directory."""
    base = os.environ.get("XDG_STATE_HOME", "")
    root = Path(base) if base.startswith("/") else Path.home() / ".local" / "state"
    directory = root / "slopmeister" / "board"
    return {
        "mode": "local",
        "origin": f"http://127.0.0.1:{board.get('port', DEFAULT_PORT)}",
        "ikarus_origins": board.get("ikarus_origins", ""),
        "actions": board.get("actions", False),
        "store": str(directory / "board.sqlite3"),
        "agent_socket": str(directory / "agent.sock"),
    }


def _private(directory: Path) -> None:
    """Create the state directory 0700 and refuse one another account could change or read."""
    directory.mkdir(mode=0o700, parents=True, exist_ok=True)
    info = directory.lstat()
    if not stat.S_ISDIR(info.st_mode) or info.st_uid != os.getuid() or info.st_mode & 0o077:
        raise ValueError(f"{directory} must be this account's own directory with mode 0700")


class LocalAgent(service.PeerServer):
    def verify_request(self, request: socket.socket, client_address: object) -> bool:
        # macOS has no SO_PEERCRED. There the 0700 directory and 0600 socket admit this account.
        return not hasattr(socket, "SO_PEERCRED") or super().verify_request(request, client_address)


class LocalAgentHandler(service.AgentHandler):
    stopping = False

    def handle(self) -> None:
        super().handle()
        # Shut down only after the reply is written, so the stop command sees its answer.
        if self.stopping:
            threading.Thread(target=self.server.web.shutdown, daemon=True).start()

    def reply(self, line: bytes) -> dict:
        """The agent calls plus status and stop, which only the local board offers."""
        config = self.server.settings
        request = json.loads(line) if line.endswith(b"\n") else None
        operation = request.get("op") if isinstance(request, dict) else None
        if operation == "status":
            return {"board": "local", "url": config["origin"] + "/"}
        if operation == "stop":
            self.stopping = True
            return {"board": "local", "stopped": True}
        if operation in service.NOTIFIER:
            raise store.Refused("the local board has no notifier")
        question = request.get("question") if operation == "post" else None
        if isinstance(question, dict) and "actions" in question and not config["actions"]:
            raise store.Refused("action buttons are off on the local board, see docs/board.md")
        return service.reply_to(config, line)


def serve(board: dict) -> None:
    """Serve the page and data routes on 127.0.0.1 and the agent socket until a stop request."""
    config = settings(board)
    _private(Path(config["store"]).parent)
    port = int(config["origin"].rpartition(":")[2])
    # The port binds first, so a second board fails before it replaces the running one's socket.
    web = ThreadingHTTPServer(("127.0.0.1", port), service.WebHandler)
    web.daemon_threads = True
    web.settings = config
    account = pwd.getpwuid(os.getuid()).pw_name
    agent = LocalAgent(
        service.SocketSpec(config["agent_socket"], LocalAgentHandler, account), config
    )
    agent.web = web
    threading.Thread(target=agent.serve_forever, daemon=True).start()
    print(f"decision-board: local board on {config['origin']}/", file=sys.stderr, flush=True)
    try:
        web.serve_forever()
    finally:
        agent.shutdown()
        agent.server_close()
        web.server_close()
        Path(config["agent_socket"]).unlink(missing_ok=True)


def status(board: dict) -> dict:
    try:
        return service.call(settings(board), {"op": "status"}) | {"running": True}
    except service.Unreachable:
        return {"board": "local", "running": False}


def start(board: dict) -> dict:
    """Start the local board in its own session unless it already runs, then wait for it."""
    running = status(board)
    if running["running"]:
        return running
    directory = Path(settings(board)["store"]).parent
    _private(directory)
    log = directory / "board.log"
    # The directory that holds this package, so the child imports the same code by name.
    root = Path(__file__).resolve().parents[len(__package__.split("."))]
    descriptor = os.open(log, os.O_WRONLY | os.O_CREAT | os.O_APPEND | os.O_NOFOLLOW, 0o600)
    with os.fdopen(descriptor, "ab") as output:
        child = subprocess.Popen(
            [sys.executable, "-B", "-m", f"{__package__}.cli", "serve-local"],
            cwd=root,
            env={**os.environ, "PYTHONPATH": str(root)},
            stdin=subprocess.DEVNULL,
            stdout=output,
            stderr=output,
            start_new_session=True,
        )
    deadline = time.monotonic() + START_SECONDS
    while time.monotonic() < deadline and child.poll() is None:
        running = status(board)
        if running["running"]:
            return running
        time.sleep(POLL_SECONDS)
    raise ValueError(f"the local board did not start, see {log}")


def stop(board: dict) -> dict:
    config = settings(board)
    try:
        service.call(config, {"op": "stop"})
    except service.Unreachable:
        return {"board": "local", "running": False}
    # The board removes its socket last, and a status call during that shutdown gets a reset.
    deadline = time.monotonic() + START_SECONDS
    while time.monotonic() < deadline and os.path.lexists(config["agent_socket"]):
        time.sleep(POLL_SECONDS)
    return status(board)
