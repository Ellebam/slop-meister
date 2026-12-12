"""Manager bot single-call helpers: bot-reply, bot-ask-board and fail-closed bot-clear-push.

Replaces multi-turn Write + orchestration send + multi-SSH + board.py + inline notes steps for
routine non-relay manager replies, board posts and post-review push-gate clearances.
"""

import argparse
import io
import json
import os
from pathlib import Path
import re
import sys

from slopmeister.session import (
    board,
    comm_push,
    comm_wire,
    launch_identity,
    prompt_record,
    remote_ssh,
    worker_status_read,
)

NOTE_KEY = re.compile(r"[A-Za-z0-9_.:/-]{1,80}")
NOTES_LIMIT = 8192
CLEAR_PUSH_HELP = (
    "Fail-closed push-gate clearance sent only after the manager completes full-diff review. "
    "Extra checks (HEAD, base, clean tree, leak scan) add to, never replace, full-diff review."
)


def _validate_host_and_to(host: str, to_addr: str) -> tuple[list[str], str]:
    if host != "local" and not remote_ssh.ALIAS.fullmatch(host):
        raise comm_wire.CommError("invalid --host alias")
    if host == "local":
        if comm_wire.RUN_TARGET.fullmatch(to_addr) or comm_wire.HANDLE.fullmatch(to_addr):
            return [], to_addr
        raise comm_wire.CommError("local --to must be run:<id> or term_<id> from roster/notes")
    if not comm_wire.HANDLE.fullmatch(to_addr):
        raise comm_wire.CommError(
            "paired-host --to must be term_<id> from roster/notes, not From text"
        )
    return ["--on", host], to_addr


def _read_note_lines(path: Path) -> list[str]:
    if not path.exists():
        return []
    with os.fdopen(launch_identity.open_nofollow(path), "rb") as stream:
        if not launch_identity.regular_file(os.fstat(stream.fileno()), owned=True):
            raise comm_wire.CommError("notes file must be an owned regular file")
        raw = stream.read(NOTES_LIMIT + 1)
    if len(raw) > NOTES_LIMIT:
        raise comm_wire.CommError(
            f"notes file already exceeds {NOTES_LIMIT} bytes; trim stale lines first"
        )
    return raw.decode("utf-8").splitlines()


def _replace_keyed_line(lines: list[str], prefix: str, entry: str) -> list[str]:
    replaced = False
    updated = []
    for line in lines:
        if line.startswith(prefix):
            if not replaced:
                updated.append(entry)
                replaced = True
        else:
            updated.append(line)
    return updated if replaced else [*updated, entry]


def _validate_note_args(
    note_file: str | None, note_key: str | None, note: str | None, *, require_note: bool
) -> list[str] | None:
    if not note_file:
        if note is not None and ("\n" in note or "\r" in note):
            raise comm_wire.CommError("--note must be a single line")
        return None
    if not note_key or not NOTE_KEY.fullmatch(note_key):
        raise comm_wire.CommError("valid --note-key is required with --note-file")
    if require_note and note is None:
        raise comm_wire.CommError("--note must be a single line")
    if note is not None and ("\n" in note or "\r" in note):
        raise comm_wire.CommError("--note must be a single line")
    return _read_note_lines(Path(note_file))


def _encode_note_update(lines: list[str], note_key: str, note: str) -> bytes:
    prefix = f"- [{note_key}] "
    updated = _replace_keyed_line(lines, prefix, prefix + note)
    encoded = ("\n".join(updated) + "\n").encode("utf-8")
    if len(encoded) > NOTES_LIMIT:
        raise comm_wire.CommError(
            f"notes file would exceed {NOTES_LIMIT} bytes; trim stale lines first"
        )
    return encoded


def _plan_note_update(
    note_file: str | None, note_key: str | None, note: str | None
) -> bytes | None:
    """Build updated notes bytes with keyed line replacement and strict 8 KB cap."""
    lines = _validate_note_args(note_file, note_key, note, require_note=True)
    if lines is None or note_key is None or note is None:
        return None
    return _encode_note_update(lines, note_key, note)


def _commit_note(note_file: str | None, data: bytes | None) -> tuple[bool, str | None]:
    if not note_file or data is None:
        return False, None
    try:
        launch_identity.replace_bytes(Path(note_file), data)
    except OSError as error:
        return False, f"notes update failed after send: {error}"
    return True, None


def _bot_send(
    route_args: list[str], to_arg: str, subject: str, body: str, retry_request: str | None = None
) -> tuple[bool | str, str | None, str | None, str]:
    binary = comm_wire.orca_binary()
    cmd = ["orchestration", "send", *route_args, "--to", to_arg, "--type", "handoff"]
    if retry_request:
        if not comm_wire.RETRY_ID.fullmatch(retry_request):
            raise comm_wire.CommError("invalid --retry-request identifier")
        cmd += ["--retry-request", retry_request]
    cmd += ["--subject", subject, "--body-file", "-", "--json", "--full"]
    return comm_wire.send_once(binary, cmd, body)


def run_bot_reply(args: argparse.Namespace) -> tuple[int, dict]:
    route_args, to_arg = _validate_host_and_to(args.host, args.to)
    if args.workspace:
        worker_status_read.workspace_path(args.workspace)
    comm_wire.check_roster(args.roster, args.host, args.workspace, to_arg)
    body = comm_wire.read_body(args.body, args.body_file)
    note_bytes = _plan_note_update(args.note_file, args.note_key, args.note)
    sent, msg_id, req_id, error = _bot_send(
        route_args, to_arg, args.subject, body, args.retry_request
    )
    if sent is not True:
        return 1, {
            "ok": False,
            "sent": sent,
            "message_id": msg_id,
            "request_id": req_id,
            "note_updated": False,
            "error": error,
        }
    updated, note_error = _commit_note(args.note_file, note_bytes)
    result = {
        "ok": note_error is None,
        "sent": True,
        "message_id": msg_id,
        "request_id": req_id,
        "note_updated": updated,
    }
    if note_error:
        return 1, result | {"note_error": note_error, "error": note_error}
    return 0, result


def _read_question_bytes(source: str) -> bytes:
    if source == "-":
        raw = sys.stdin.buffer.read(comm_wire.MAX_BODY_BYTES + 1)
    else:
        with os.fdopen(launch_identity.open_nofollow(Path(source)), "rb") as stream:
            if not launch_identity.regular_file(os.fstat(stream.fileno()), owned=True):
                raise comm_wire.CommError("question file must be an owned regular file")
            raw = stream.read(comm_wire.MAX_BODY_BYTES + 1)
    if len(raw) > comm_wire.MAX_BODY_BYTES:
        raise comm_wire.CommError("question JSON exceeds size limit")
    return raw


def _post_board_question(args: argparse.Namespace, raw: bytes) -> dict:
    post_ns = argparse.Namespace(
        run=args.run,
        board=args.board,
        config=args.config,
        environment=args.environment,
        image=[],
    )
    saved_stdin = sys.stdin
    sys.stdin = io.TextIOWrapper(io.BytesIO(raw), encoding="utf-8")
    try:
        return board._post(post_ns)
    finally:
        sys.stdin = saved_stdin


def _board_note_line(number: int, issuing: str, url: str, note: str | None, title: object) -> str:
    suffix = note if note else str(title or "")[:80]
    base = f"Board #{number} ({issuing}) {url}"
    return f"{base} | {suffix}" if suffix else base


def _finish_board_note(
    note_file: str | None, note_key: str | None, lines: list[str] | None, note_line: str
) -> tuple[bool, str | None]:
    if not note_file or lines is None or note_key is None:
        return False, None
    try:
        note_bytes = _encode_note_update(lines, note_key, note_line)
    except comm_wire.CommError as error:
        return False, str(error)
    return _commit_note(note_file, note_bytes)


def _board_response(
    receipt: tuple[int, str, str],
    delivery: tuple[bool | str, str | None, str | None, str],
    note_status: tuple[bool, str | None],
) -> tuple[int, dict]:
    number, issuing, url = receipt
    sent, msg_id, send_req, error = delivery
    updated, note_error = note_status
    ok = sent is True and note_error is None
    result = {
        "ok": ok,
        "number": number,
        "board": issuing,
        "url": url,
        "sent": sent,
        "message_id": msg_id,
        "send_request_id": send_req,
        "note_updated": updated,
    }
    if note_error:
        result["note_error"] = note_error
    if sent is not True:
        result["error"] = error
    elif note_error:
        result["error"] = note_error
    return (0, result) if ok else (1, result)


def run_bot_ask_board(args: argparse.Namespace) -> tuple[int, dict]:
    route_args, to_arg = _validate_host_and_to(args.host, args.to)
    if args.workspace:
        worker_status_read.workspace_path(args.workspace)
    comm_wire.check_roster(args.roster, args.host, args.workspace, to_arg)
    if not prompt_record.BOT.fullmatch(args.run):
        raise comm_wire.CommError("--run must be a bot address such as bot:Lead")
    lines = _validate_note_args(args.note_file, args.note_key, args.note, require_note=False)
    raw = _read_question_bytes(args.question_json)
    question = json.loads(raw)
    title = question.get("title") if isinstance(question, dict) else ""
    posted = _post_board_question(args, raw)
    number, issuing, url = posted.get("number"), posted.get("board"), posted.get("url", "")
    if not isinstance(number, int) or issuing not in board.BOARDS:
        raise comm_wire.CommError("board post returned incomplete receipt")
    note_line = _board_note_line(number, issuing, url, args.note, title)
    body = f"Posted on decision board as #{number} ({issuing}): {url}"
    delivery = _bot_send(route_args, to_arg, args.worker_subject, body)
    note_status = _finish_board_note(args.note_file, args.note_key, lines, note_line)
    return _board_response((number, issuing, url), delivery, note_status)


def run_bot_clear_push(args: argparse.Namespace) -> tuple[int, dict]:
    route_args, to_arg = _validate_host_and_to(args.host, args.to)
    ws = str(worker_status_read.workspace_path(args.workspace))
    comm_wire.check_roster(args.roster, args.host, ws, to_arg)
    comm_push.validate_git_refs(args.head, args.base)
    body = comm_wire.read_body(args.body, args.body_file)
    if args.head.lower() not in (args.subject + "\n" + body).lower():
        raise comm_wire.CommError("push-gate clearance subject or body must name --head")
    note_bytes = _plan_note_update(args.note_file, args.note_key, args.note)
    checks = comm_push.verify_push(args.host, ws, args.head, args.base, args.check_leak)
    if not all(checks.values()):
        return 1, {
            "ok": False,
            "cleared": False,
            "sent": False,
            "checks": checks,
            "error": "fail-closed push verification did not pass; nothing sent",
        }
    sent, msg_id, req_id, error = _bot_send(
        route_args, to_arg, args.subject, body, args.retry_request
    )
    if sent is not True:
        return 1, {
            "ok": False,
            "cleared": False,
            "sent": sent,
            "message_id": msg_id,
            "request_id": req_id,
            "checks": checks,
            "note_updated": False,
            "error": error,
        }
    updated, note_error = _commit_note(args.note_file, note_bytes)
    result = {
        "ok": note_error is None,
        "cleared": True,
        "sent": True,
        "message_id": msg_id,
        "request_id": req_id,
        "checks": checks,
        "note_updated": updated,
    }
    if note_error:
        return 1, result | {"note_error": note_error, "error": note_error}
    return 0, result


def _add_target_args(parser: argparse.ArgumentParser, *, workspace_required: bool = False) -> None:
    parser.add_argument("--host", required=True, help="'local' or declared paired alias")
    parser.add_argument("--workspace", required=workspace_required, help="Verified worker path")
    parser.add_argument("--roster", help="Optional bot roster.json to verify host and workspace")
    parser.add_argument("--to", required=True, help="Verified run:<id> (local) or term_<id>")


def _add_note_args(parser: argparse.ArgumentParser) -> None:
    parser.add_argument("--note-file", help="Bot notes file to update with keyed line replacement")
    parser.add_argument("--note-key", help="Key for in-place line replacement (max 8 KB total)")
    parser.add_argument("--note", help="Single-line note text for --note-key")


def _add_body_args(parser: argparse.ArgumentParser) -> None:
    parser.add_argument("--subject", required=True)
    parser.add_argument("--body")
    parser.add_argument("--body-file")
    parser.add_argument("--retry-request")


def register_subcommands(sub: argparse._SubParsersAction) -> None:
    reply = sub.add_parser(
        "bot-reply",
        help="Send a routine non-relay manager reply and update keyed bot notes in one call",
    )
    _add_target_args(reply)
    _add_body_args(reply)
    _add_note_args(reply)

    ask = sub.add_parser(
        "bot-ask-board",
        help="Post one board question, notify worker with number/board/url, and update notes",
    )
    ask.add_argument("--run", required=True, help="Bot address, e.g. bot:Lead")
    ask.add_argument("--question-json", required=True, help="Question JSON file or - for stdin")
    ask.add_argument("--board", choices=board.BOARDS)
    ask.add_argument("--config")
    ask.add_argument("--environment")
    _add_target_args(ask)
    ask.add_argument("--worker-subject", required=True)
    _add_note_args(ask)

    clear = sub.add_parser("bot-clear-push", help=CLEAR_PUSH_HELP, description=CLEAR_PUSH_HELP)
    _add_target_args(clear, workspace_required=True)
    clear.add_argument("--head", required=True, help="Reviewed commit SHA (7-40 hex chars)")
    clear.add_argument("--base", help="Optional base commit/ref that must be an ancestor of HEAD")
    clear.add_argument("--check-leak", action="store_true", help="Run repo quality/leak scan")
    _add_body_args(clear)
    _add_note_args(clear)


def dispatch(args: argparse.Namespace) -> tuple[int, dict]:
    handlers = {
        "bot-reply": run_bot_reply,
        "bot-ask-board": run_bot_ask_board,
        "bot-clear-push": run_bot_clear_push,
    }
    return handlers[args.operation](args)
