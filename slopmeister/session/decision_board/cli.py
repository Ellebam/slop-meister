"""Entry point for the decision board service, relay, notifier and local board."""

import argparse
import json
import os
from pathlib import Path
import re
import shlex
import socket
import sqlite3
import stat
import subprocess
import sys
import tempfile

from . import local, notice, service

HOST_CONFIG = Path("/etc/slopmeister/decision-board.json")
MAX_SETTINGS_BYTES = 4096
SERVICE_KEYS = (
    "store",
    "web_socket",
    "agent_socket",
    "origin",
    "operator",
    "web_user",
    "agent_user",
    "orca",
)


def load_settings(path: Path) -> dict:
    descriptor = os.open(str(path), os.O_RDONLY | os.O_NONBLOCK | os.O_NOFOLLOW)
    with os.fdopen(descriptor, "rb") as stream:
        info = os.fstat(stream.fileno())
        safe = (
            stat.S_ISREG(info.st_mode)
            and info.st_uid in (0, os.getuid())
            and not (info.st_mode & 0o022)
        )
        if not safe:
            raise ValueError(f"unsafe board settings {path}")
        data = stream.read(MAX_SETTINGS_BYTES + 1)
    settings = json.loads(data[:MAX_SETTINGS_BYTES]) if len(data) <= MAX_SETTINGS_BYTES else None
    if not isinstance(settings, dict) or not all(isinstance(v, str) for v in settings.values()):
        raise ValueError(f"invalid board settings {path}")
    return settings


def _relay(args: argparse.Namespace) -> dict:
    """The fixed entry's side of the SSH route: one request from stdin, its reply on stdout."""
    line = sys.stdin.buffer.readline(service.MAX_REQUEST + 1)
    try:
        return service.call(load_settings(Path(args.config)), json.loads(line))
    except service.Unreachable as error:
        return {"error": str(error), "unreachable": True}
    except ValueError as error:
        return {"error": str(error)}


def sender(settings: dict, channel: str) -> None:
    """Send only inside the terminal Orca created for this service."""
    handle = os.environ.get("ORCA_TERMINAL_HANDLE", "")
    if not re.fullmatch(r"term_[A-Za-z0-9_-]{1,128}", handle):
        raise ValueError("the sender needs its own Orca terminal")
    with socket.socket(socket.AF_UNIX) as connection:
        connection.connect(channel)
        connection.sendall(handle.encode() + b"\n")
        if connection.recv(1) != b"1":
            raise ValueError("the notifier did not accept this terminal")
        notice.notify_pending(settings, connection)


def _launch_sender(orca: str, entry: Path, config_and_channel: tuple[Path, str]) -> str:
    config, channel = config_and_channel
    command = shlex.join(
        [
            "/usr/bin/setpriv",
            "--no-new-privs",
            sys.executable,
            "-IB",
            str(entry),
            "sender",
            "--config",
            str(config),
            "--channel",
            channel,
        ]
    )
    created = notice._orca(
        [
            orca,
            "terminal",
            "create",
            "--worktree",
            f"path:{Path.cwd()}",
            "--title",
            "Decision board notices",
            "--command",
            f"ulimit -c 0 && exec {command}",
            "--json",
        ]
    )
    terminal = created.get("terminal")
    handle = terminal.get("handle") if isinstance(terminal, dict) else None
    if not handle or not isinstance(handle, str):
        raise ValueError("Orca did not create the notifier terminal")
    return handle


def _sd_notify_ready() -> None:
    ready = os.environ.get("NOTIFY_SOCKET")
    if ready:
        with socket.socket(socket.AF_UNIX, socket.SOCK_DGRAM) as status:
            status.sendto(b"READY=1", "\0" + ready[1:] if ready.startswith("@") else ready)


def notify(settings: dict, entry: Path, config: Path) -> None:
    """A private connection ties the Orca sender's lifetime to this systemd process."""
    with tempfile.TemporaryDirectory(
        prefix="board-", dir=os.environ.get("RUNTIME_DIRECTORY", "/tmp")
    ) as directory:
        channel = str(Path(directory) / "sender")
        with socket.socket(socket.AF_UNIX) as listener:
            listener.bind(channel)
            listener.listen(1)
            listener.settimeout(notice.ORCA_SECONDS)
            handle = _launch_sender(settings["orca"], entry, (config, channel))
            connection, _ = listener.accept()
    with connection, connection.makefile("rb") as stream:
        connection.settimeout(notice.ORCA_SECONDS)
        if stream.readline(150) != handle.encode() + b"\n":
            raise ValueError("wrong Orca sender terminal")
        connection.sendall(b"1")
        _sd_notify_ready()
        print(f"decision-board: sender ready {handle}", file=sys.stderr)
        connection.settimeout(None)
        for line in stream:
            sys.stderr.buffer.write(line)
            sys.stderr.buffer.flush()
        raise OSError("the decision board sender disconnected")


def _service(args: argparse.Namespace) -> None:
    settings = load_settings(Path(args.config))
    missing = [key for key in SERVICE_KEYS if not settings.get(key)]
    if missing:
        raise ValueError(f"board settings lack {', '.join(missing)}")
    if os.path.realpath(settings["web_socket"]) == os.path.realpath(settings["agent_socket"]):
        raise ValueError("board settings name one socket for the web page and the agent")
    if args.command == "serve":
        service.serve(settings)
    elif args.command == "sender":
        sender(settings, args.channel)
    else:
        notify(settings, Path(sys.argv[0]).resolve(), Path(args.config).resolve())


COMMANDS = {
    "request": _relay,
    "serve": _service,
    "notify": _service,
    "sender": _service,
    "serve-local": lambda args: local.serve(local.load()),
}


def _parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(prog="decision-board")
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser("serve-local")
    for name in ("request", "serve", "notify", "sender"):
        command = commands.add_parser(name)
        command.add_argument("--config", default=str(HOST_CONFIG))
        if name == "sender":
            command.add_argument("--channel", required=True)
    return parser


def main(argv: list[str]) -> int:
    args = _parser().parse_args(argv)
    try:
        reply = COMMANDS[args.command](args)
    except (OSError, ValueError, RuntimeError, sqlite3.Error, subprocess.SubprocessError) as error:
        print(f"board: {error}", file=sys.stderr)
        return 1
    if reply is not None:
        print(json.dumps(reply, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
