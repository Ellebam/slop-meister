"""Post a question to the operator's decision board and pick up its answer, see docs/board.md."""

import argparse
import base64
import json
import os
from pathlib import Path
import stat
import subprocess
import sys

from slopmeister.session import hosts, launch_identity, remote_ssh
from slopmeister.session.decision_board import actions as board_actions
from slopmeister.session.decision_board import local, service, validation

HOST_COMMAND = ("/usr/local/bin/decision-board", "request")
HOST_CONFIG = Path("/etc/slopmeister/decision-board.json")
# The group of the hosts file that names the board's machine.
PART = "board"
COMMAND_SECONDS = 30
MAX_SETTINGS_BYTES = 4096
# ssh exits 255 when it reaches no host, and also when the session drops after a stored post.
SSH_FAILED = 255
BOARDS = ("remote", "local")


def _private_bytes(path: Path, limit: int, name: str) -> bytes:
    """A regular file only this account or root can change, read without blocking on a pipe."""
    descriptor = launch_identity.open_nofollow(str(path), os.O_RDONLY | os.O_NONBLOCK)
    with os.fdopen(descriptor, "rb") as stream:
        info = os.fstat(stream.fileno())
        if (
            not launch_identity.regular_file(info)
            or info.st_uid not in (0, os.getuid())
            or info.st_mode & 0o022
        ):
            raise ValueError(f"unsafe {name} {path}")
        return stream.read(limit + 1)


def _settings(path: Path) -> dict:
    data = _private_bytes(path, MAX_SETTINGS_BYTES, "board settings")
    settings = json.loads(data[:MAX_SETTINGS_BYTES]) if len(data) <= MAX_SETTINGS_BYTES else None
    if not isinstance(settings, dict) or not all(isinstance(v, str) for v in settings.values()):
        raise ValueError(f"invalid board settings {path}")
    return settings


def _remote(settings: dict, request: dict) -> dict:
    """Run the board's fixed entry on its host over the pinned SSH route, the request on stdin."""
    command = remote_ssh.argv(
        Path.home(), settings.get("host", ""), " ".join(remote_ssh.shq(p) for p in HOST_COMMAND)
    )
    try:
        result = subprocess.run(
            command,
            input=json.dumps(request, ensure_ascii=False).encode(),
            capture_output=True,
            timeout=COMMAND_SECONDS,
        )
    except FileNotFoundError as error:
        raise service.Unreachable(f"no ssh to reach the decision board: {error}") from None
    except subprocess.TimeoutExpired:
        # Like a drop, the board may have stored the post before its reply was lost.
        raise service.Unreachable("the decision board's host did not answer in time") from None
    if result.returncode == SSH_FAILED:
        raise service.Unreachable("ssh did not reach the decision board's host")
    if len(result.stdout) > service.MAX_REPLY:
        raise ValueError("the decision board sent an oversized reply")
    reply = json.loads(result.stdout) if result.returncode == 0 else None
    if not isinstance(reply, dict):
        raise ValueError("the decision board's host did not answer, see docs/board.md")
    if reply.get("unreachable") is True:
        raise service.Unreachable(str(reply.get("error")))
    if "error" in reply:
        raise ValueError(str(reply["error"]))
    return reply


def _away() -> tuple[str, str] | None:
    """The board's machine and this one's alias from the hosts file, or nothing without a board."""
    # Only a missing entry means no board. A link without a target or a folder that cannot be
    # searched is an error the reader or the caller reports.
    try:
        (Path.home() / hosts.HOSTS).lstat()
    except FileNotFoundError:
        return None
    # Another account that could replace either file or a folder above it could route the answers.
    remote_ssh.private(Path.home(), Path(hosts.HOSTS), "hosts file")
    host = hosts.host(Path.home(), PART)
    if host is None:
        return None
    remote_ssh.private(Path.home(), Path(hosts.HOST_ALIAS), "machine alias")
    return host, hosts.own(Path.home())


def _remote_settings(args: argparse.Namespace) -> dict | None:
    """The remote board: --config, else the board's machine that the hosts file names.

    Named settings always mean the board on this machine, as its own fixed entry uses them.
    """
    if args.config:
        return _settings(Path(args.config))
    away = _away()
    if away is None:
        return None
    host, own = away
    # The board's host reaches a question from another machine through that machine's alias,
    # which is also the name of its paired Orca environment there.
    return _settings(HOST_CONFIG) if host == own else {"host": host, "environment": own}


def _mode(args: argparse.Namespace) -> str:
    """The board.json mode, else remote when a remote board is set up, else local."""
    return local.load().get("mode") or ("remote" if _remote_settings(args) else "local")


def _board_settings(args: argparse.Namespace, board: str) -> dict:
    if board == "local":
        return local.settings(local.load())
    settings = _remote_settings(args)
    if settings is None:
        raise ValueError("no remote board is set up, see docs/board.md")
    return settings


def _ask(args: argparse.Namespace, request: dict, board: str) -> dict:
    """One request to the named board. Its transport follows its settings, never the OS."""
    request = {"environment": args.environment, **request, "run": args.run}
    settings = _board_settings(args, board)
    over_ssh = board == "remote" and "host" in settings
    if request["environment"] is None:
        request["environment"] = settings.get("environment", "") if over_ssh else ""
    return _remote(settings, request) if over_ssh else service.call(settings, request)


def _plot() -> dict:
    """The delivered session's plot, or nothing outside a delivered configuration."""
    snapshot = Path(__file__).resolve().parents[2]
    if snapshot.name != "snapshot" or snapshot.parent.name not in {
        "slopmeister-config",
        ".slopmeister-config",
    }:
        return {}
    state = launch_identity.private_json(snapshot.parent / "state.json", "session configuration")
    if not state.get("plot"):
        raise ValueError("the delivered configuration lacks its plot")
    return {"plot": state["plot"]}


def _images(names: list[str]) -> list[str]:
    """Each screenshot as base64, checked before any request, so a bad file sends nothing."""
    shots = []
    for name in names:
        # A named pipe would block the open, and an oversized file is refused before it is read.
        with os.fdopen(os.open(name, os.O_RDONLY | os.O_NONBLOCK), "rb") as stream:
            info = os.fstat(stream.fileno())
            if not stat.S_ISREG(info.st_mode) or info.st_size > validation.MAX_IMAGE_BYTES:
                raise ValueError(f"{name} is not a file of at most 1 MiB")
            shot = base64.b64encode(stream.read(validation.MAX_IMAGE_BYTES)).decode()
        try:
            validation.images([shot])
        except ValueError as error:
            raise ValueError(f"{name}: {error}") from None
        shots.append(shot)
    # Checks the count.
    validation.images(shots)
    return shots


def _post(args: argparse.Namespace) -> dict:
    shots = _images(args.image)
    question = json.loads(sys.stdin.buffer.read(service.MAX_REQUEST + 1))
    actions = question.get("actions") if isinstance(question, dict) else None
    if isinstance(actions, list) and len(actions) >= 2:
        # Offers Approve all. An older board refuses the field, so no press is ever lost.
        question = {**question, "approve_all": True}
    if shots:
        question = {**question, "images": shots}
    reply = _send_post(args, {"op": "post", "question": question} | _plot())
    if shots and reply["board"] == "local":
        print("board: the local board page shows no screenshots, only Ikarus does", file=sys.stderr)
    return reply


def _send_post(args: argparse.Namespace, request: dict) -> dict:
    if args.board:
        return {**_ask(args, request, args.board), "board": args.board}
    if _mode(args) == "remote":
        try:
            if "host" not in _board_settings(args, "remote"):
                # The board's socket refuses before it reads a request, so the post may move.
                return {**_ask(args, request, "remote"), "board": "remote"}
            # A list stores nothing, so only a board the list cannot reach lets the post move.
            _ask(args, {"op": "list"}, "remote")
        except service.Unreachable as error:
            print(f"board: remote board: {error}, posting to the local board", file=sys.stderr)
        else:
            return _remote_post(args, request)
    try:
        return {**_ask(args, request, "local"), "board": "local"}
    except service.Unreachable:
        raise ValueError("no board took the question, start one with task board:start") from None


def _remote_post(args: argparse.Namespace, request: dict) -> dict:
    """Post to a remote board that just answered. A lost reply may hide a stored question, so the
    post never moves, and the board returns the stored number for a repeat."""
    for attempt in (1, 2):
        try:
            return {**_ask(args, request, "remote"), "board": "remote"}
        except service.Unreachable as error:
            print(f"board: remote board: {error}, attempt {attempt} of 2", file=sys.stderr)
    raise ValueError(
        "the remote board may have stored the question, run the same post again with"
        " --board remote when it answers, it returns the same number"
    )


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
    expected = json.loads(_private_bytes(path, service.MAX_REQUEST, "expect file"))
    if not isinstance(expected, dict | list):
        raise ValueError("the expect file holds one action object or a list of them")
    return expected


def _body_differs(pressed: dict) -> str:
    """Why the body file on disk is not the approved text, or nothing when it is."""
    path = pressed["target"].get("body_file")
    if not path:
        return ""
    try:
        # The command reads the file again later, so no other account may change it until then.
        remote_ssh.private(Path("/"), Path(path).relative_to("/"), "body file")
    except ValueError as error:
        return str(error)
    except OSError:
        return "the body file could not be read"
    return _content_differs(path, pressed["text"])


def _content_differs(path: str, text: str) -> str:
    try:
        # A named pipe would block the open and stall every other approved action of the press.
        descriptor = os.open(path, os.O_RDONLY | os.O_NONBLOCK)
        # No newline translation, so the comparison sees the bytes the forge client sends.
        with open(descriptor, encoding="utf-8", newline="") as stream:
            if not stat.S_ISREG(os.fstat(descriptor).st_mode):
                raise OSError("not a regular file")
            content = stream.read(board_actions.MAX_BODY + 1)
    except OSError, UnicodeDecodeError:
        return "the body file could not be read"
    if len(content) > board_actions.MAX_BODY:
        return f"the body file is longer than {board_actions.MAX_BODY} characters"
    return "" if content == text else "the body file differs from the approved text"


def _approve_all(args: argparse.Namespace, answer: dict) -> None:
    """Print each approved action of an approve_all question, and each refused one with why."""
    matched = answer.get("matched")
    refused = list(answer.get("refused") or [])
    approved = []
    for action in matched if isinstance(matched, list) else []:
        reason = _body_differs(action)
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
    reason = _body_differs(approved) if approved else answer.get("reason", "")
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
    board = args.board
    question = _ask(args, request, board)
    if question["answer"] is None:
        raise ValueError(f"question {args.number} has no answer yet")
    if "actions" in question:
        # A plain pickup keeps the question, so pickup --once --expect can still approve it.
        (_approve_all if question.get("approve_all") else _approve)(args, question["answer"])
        return
    # Ordinary pickup keeps the answer retryable until printing succeeds.
    print(json.dumps(question), flush=True)
    if not args.once:
        _ask(args, {"op": "remove", "number": args.number}, board)


COMMANDS = {
    "post": _post,
    "pickup": _pickup,
    "withdraw": lambda args: _ask(args, {"op": "withdraw", "number": args.number}, args.board),
    "list": lambda args: _ask(args, {"op": "list"}, args.board or _mode(args)),
    "start": lambda args: local.start(local.load()),
    "stop": lambda args: local.stop(local.load()),
    "status": lambda args: local.status(local.load()),
}


def _parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(prog="board")
    commands = parser.add_subparsers(dest="command", required=True)
    for name in COMMANDS:
        command = commands.add_parser(name)
        if name in ("start", "stop", "status"):
            continue
        command.add_argument("--config", help="the remote board's settings file")
        command.add_argument("--run", required=True)
        # Two boards can issue the same number, so a numbered command names its board.
        command.add_argument("--board", choices=BOARDS, required=name not in ("list", "post"))
        if name == "post":
            command.add_argument(
                "--image", action="append", default=[], help="a PNG or JPEG of at most 1 MiB"
            )
        if name in ("pickup", "withdraw"):
            command.add_argument("--number", required=True, type=int)
        if name == "pickup":
            command.add_argument("--once", action="store_true", help="consume before delivery")
            command.add_argument("--expect", help="file with the action from a fresh read")
        # The asking machine's Orca environment, by default its alias, which a remote board
        # uses with the Run to tell this machine's questions from another's.
        command.add_argument("--environment")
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
