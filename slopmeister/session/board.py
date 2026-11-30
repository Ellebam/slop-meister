"""Post a question to the operator's decision board and pick up its answer, see docs/board.md."""

import argparse
import json
import os
from pathlib import Path
import re
import shlex
import socket
import subprocess
import sys
import tempfile

from slopmeister.session import (
    board_actions,
    board_service,
    hosts,
    launch_identity,
    remote_ssh,
)

HOST_COMMAND = ("/usr/local/bin/decision-board", "request")
HOST_CONFIG = Path("/etc/slopmeister/decision-board.json")
# The group of the hosts file that names the board's machine.
PART = "board"
COMMAND_SECONDS = 30
MAX_SETTINGS_BYTES = 4096
SERVICE_KEYS = ("store", "web_socket", "agent_socket", "origin", "operator", "web_user", "orca")


def _settings(path: Path) -> dict:
    descriptor = launch_identity.open_nofollow(str(path), os.O_RDONLY | os.O_NONBLOCK)
    with os.fdopen(descriptor, "rb") as stream:
        info = os.fstat(stream.fileno())
        if (
            not launch_identity.regular_file(info)
            or info.st_uid not in (0, os.getuid())
            or info.st_mode & 0o022
        ):
            raise ValueError(f"unsafe board settings {path}")
        data = stream.read(MAX_SETTINGS_BYTES + 1)
    settings = json.loads(data[:MAX_SETTINGS_BYTES]) if len(data) <= MAX_SETTINGS_BYTES else None
    if not isinstance(settings, dict) or not all(isinstance(v, str) for v in settings.values()):
        raise ValueError(f"invalid board settings {path}")
    return settings


def _remote(host: str, request: dict) -> dict:
    """Run the board's fixed entry on its host over the pinned SSH route, the request on stdin."""
    command = remote_ssh.argv(Path.home(), host, " ".join(remote_ssh.shq(p) for p in HOST_COMMAND))
    result = subprocess.run(
        command,
        input=json.dumps(request, ensure_ascii=False).encode(),
        capture_output=True,
        timeout=COMMAND_SECONDS,
    )
    if len(result.stdout) > board_service.MAX_REPLY:
        raise ValueError("the decision board sent an oversized reply")
    reply = json.loads(result.stdout) if result.returncode == 0 else None
    if not isinstance(reply, dict):
        raise ValueError("the decision board's host did not answer, see docs/board.md")
    if "error" in reply:
        raise ValueError(str(reply["error"]))
    return reply


def _away(args: argparse.Namespace) -> tuple[str, str]:
    """The board's machine and this one's alias when they differ, else two empty names.

    Named settings always mean the board on this machine, as its own fixed entry uses them.
    """
    if args.config:
        return "", ""
    # Only a missing entry means no board. A link without a target or a folder that cannot be
    # searched is an error the reader or the caller reports.
    try:
        (Path.home() / hosts.HOSTS).lstat()
    except FileNotFoundError:
        raise ValueError("no decision board is set up on this machine") from None
    # Another account that could replace either file or a folder above it could route the answers.
    remote_ssh.private(Path.home(), Path(hosts.HOSTS), "hosts file")
    host = hosts.host(Path.home(), PART)
    if host is None:
        raise ValueError("no decision board is set up on this machine")
    remote_ssh.private(Path.home(), Path(hosts.HOST_ALIAS), "machine alias")
    own = hosts.own(Path.home())
    return ("", "") if host == own else (host, own)


def _ask(args: argparse.Namespace, request: dict) -> dict:
    # The board's host reaches a question from another machine through that machine's alias,
    # which is also the name of its paired Orca environment there. The alias also keeps apart
    # two bots of one name on two machines.
    host, own = _away(args)
    environment = own if args.environment is None else args.environment
    request = {**request, "run": args.run, "environment": environment}
    if host:
        return _remote(host, request)
    return board_service.call(_settings(Path(args.config or HOST_CONFIG)), request)


def _post(args: argparse.Namespace) -> dict:
    question = json.loads(sys.stdin.buffer.read(board_service.MAX_REQUEST + 1))
    actions = question.get("actions") if isinstance(question, dict) else None
    if isinstance(actions, list) and len(actions) >= 2:
        # Offers Approve all. An older board refuses the field, so no press is ever lost.
        question = {**question, "approve_all": True}
    request = {"op": "post", "question": question}
    snapshot = Path(__file__).resolve().parents[2]
    if snapshot.name == "snapshot" and snapshot.parent.name in {
        "slopmeister-config",
        ".slopmeister-config",
    }:
        state = launch_identity.private_json(
            snapshot.parent / "state.json", "session configuration"
        )
        if not state.get("plot"):
            raise ValueError("the delivered configuration lacks its plot")
        request["plot"] = state["plot"]
    return _ask(args, request)


def _expected(args: argparse.Namespace) -> dict | list | None:
    """The expect file, read before the take, so a bad file never consumes the press."""
    if not args.expect:
        return None
    if not args.once:
        raise ValueError("--expect needs --once, so one answer approves one action")
    # Kept unfolded, because `link/..` leads where the link's target lies, as the kernel reads it.
    path = Path.cwd() / args.expect
    # The fresh read decides the approval, so no other account may replace it before the take.
    remote_ssh.private(Path("/"), path.relative_to("/"), "expect file")
    with hosts.regular(path) as stream:
        expected = json.loads(stream.read(board_service.MAX_REQUEST + 1))
    if not isinstance(expected, dict | list):
        raise ValueError("the expect file holds one action object or a list of them")
    return expected


def _approve_all(args: argparse.Namespace, answer: dict) -> None:
    """Print each approved action of an approve_all question, and each refused one with why."""
    matched = answer.get("matched")
    refused = list(answer.get("refused") or [])
    approved = []
    for action in matched if isinstance(matched, list) else []:
        reason = board_actions.body_differs(action)
        if reason:
            refused.append({"action": action["action"], "reason": reason})
        else:
            approved.append(action)
    refused.sort(key=lambda item: item["action"])
    note = answer["note"]
    result = {"number": args.number, "approved": approved, "refused": refused, "note": note}
    print(json.dumps(result), flush=True)
    if not approved:
        reason = answer.get("reason") or "no pressed action matched its fresh read"
        raise ValueError(f"question {args.number} approves nothing: {reason}, ask again")


def _approve(args: argparse.Namespace, answer: dict) -> None:
    """Print a button answer only as its approved action, or as the reason it approves nothing."""
    # The take returns only a match. Pickup approves it after its own body file check.
    approved = answer.get("matched")
    reason = board_actions.body_differs(approved) if approved else answer.get("reason", "")
    if reason:
        approved = None
    reason = reason or "an action answer approves only through pickup --once --expect"
    note = answer["note"]
    print(json.dumps({"number": args.number, "approved": approved, "note": note}), flush=True)
    if approved is None:
        raise ValueError(f"question {args.number} approves nothing: {reason}, ask again")


def _pickup(args: argparse.Namespace) -> None:
    expected = _expected(args)
    request = {"op": "take" if args.once else "read", "number": args.number}
    if expected is not None:
        request["expect"] = expected
    question = _ask(args, request)
    if question["answer"] is None:
        raise ValueError(f"question {args.number} has no answer yet")
    if "actions" in question:
        # A plain pickup keeps the question, so pickup --once --expect can still approve it.
        (_approve_all if question.get("approve_all") else _approve)(args, question["answer"])
        return
    # Ordinary pickup keeps the answer retryable until printing succeeds.
    print(json.dumps(question), flush=True)
    if not args.once:
        _ask(args, {"op": "remove", "number": args.number})


def _relay(args: argparse.Namespace) -> dict:
    """The fixed entry's side of the SSH route: one request from stdin, its reply on stdout."""
    line = sys.stdin.buffer.readline(board_service.MAX_REQUEST + 1)
    try:
        return board_service.call(_settings(Path(args.config)), json.loads(line))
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
        board_service._notify_pending(settings, connection)


def _launch_sender(orca: str, entry: Path, config: Path, channel: str) -> str:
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
    created = board_service._orca(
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
    if not isinstance(terminal, dict) or not isinstance(terminal.get("handle"), str):
        raise ValueError("Orca did not create the notifier terminal")
    return terminal["handle"]


def notify(settings: dict, entry: Path, config: Path) -> None:
    """A private connection ties the Orca sender's lifetime to this systemd process."""
    with tempfile.TemporaryDirectory(
        prefix="board-", dir=os.environ.get("RUNTIME_DIRECTORY", "/tmp")
    ) as directory:
        channel = str(Path(directory) / "sender")
        with socket.socket(socket.AF_UNIX) as listener:
            listener.bind(channel)
            listener.listen(1)
            listener.settimeout(board_service.ORCA_SECONDS)
            handle = _launch_sender(settings["orca"], entry, config, channel)
            connection, _ = listener.accept()
    with connection, connection.makefile("rb") as stream:
        connection.settimeout(board_service.ORCA_SECONDS)
        if stream.readline(150) != handle.encode() + b"\n":
            raise ValueError("wrong Orca sender terminal")
        connection.sendall(b"1")
        ready = os.environ.get("NOTIFY_SOCKET")
        if ready:
            with socket.socket(socket.AF_UNIX, socket.SOCK_DGRAM) as status:
                status.sendto(b"READY=1", "\0" + ready[1:] if ready.startswith("@") else ready)
        print(f"decision-board: sender ready {handle}", file=sys.stderr)
        connection.settimeout(None)
        for line in stream:
            sys.stderr.buffer.write(line)
            sys.stderr.buffer.flush()
        raise OSError("the decision board sender disconnected")


def _service(args: argparse.Namespace) -> None:
    settings = _settings(Path(args.config))
    missing = [key for key in (*SERVICE_KEYS, "agent_user") if not settings.get(key)]
    if missing:
        raise ValueError(f"board settings lack {', '.join(missing)}")
    if os.path.realpath(settings["web_socket"]) == os.path.realpath(settings["agent_socket"]):
        raise ValueError("board settings name one socket for the web page and the agent")
    if args.command == "serve":
        board_service.serve(settings)
    elif args.command == "sender":
        sender(settings, args.channel)
    else:
        notify(settings, Path(sys.argv[0]).resolve(), Path(args.config).resolve())


COMMANDS = {
    "post": _post,
    "pickup": _pickup,
    "withdraw": lambda args: _ask(args, {"op": "withdraw", "number": args.number}),
    "list": lambda args: _ask(args, {"op": "list"}),
    "request": _relay,
    "serve": _service,
    "notify": _service,
    "sender": _service,
}


def _parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(prog="board")
    commands = parser.add_subparsers(dest="command", required=True)
    for name in COMMANDS:
        command = commands.add_parser(name)
        asks = name in ("post", "pickup", "withdraw", "list")
        # An agent command without named settings finds the board through the hosts file.
        command.add_argument("--config", default=None if asks else str(HOST_CONFIG))
        if asks:
            command.add_argument("--run", required=True)
            command.add_argument("--environment")
        if name in ("pickup", "withdraw"):
            command.add_argument("--number", required=True, type=int)
        if name == "pickup":
            command.add_argument("--once", action="store_true", help="consume before delivery")
            command.add_argument("--expect", help="file with the action from a fresh read")
        if name == "sender":
            command.add_argument("--channel", required=True)
    return parser


def main(argv: list[str]) -> int:
    args = _parser().parse_args(argv)
    try:
        reply = COMMANDS[args.command](args)
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        print(f"board: {error}", file=sys.stderr)
        return 1
    if reply is not None:
        print(json.dumps(reply, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
