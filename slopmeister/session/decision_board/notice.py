"""The notifier: Orca mail that names an answered or removed question to its Run."""

from contextlib import redirect_stderr
import json
import re
import select
import socket
import subprocess
import sys
import time

from . import service, store

ORCA_SECONDS = 30
NOTIFY_SECONDS = 3
RETRY_SECONDS = 300


def _paired_target(orca: str, run: str, environment: str) -> str:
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
    return target


def notice(orca: str, item: dict) -> list[str]:
    """The Orca mail that names an answered or removed question by number, never its answer."""
    run, environment = store.address(item.get("run"), item.get("environment"))
    number = int(item["number"])
    target, route, kind = f"run:{run}", [], []
    if run.startswith("bot:"):
        target, kind = run, ["--type", "status"]
        route = ["--on", environment] if environment else []
    elif environment:
        target = _paired_target(orca, run, environment)
        route = ["--on", environment]
    event = "was removed by the operator" if item.get("removed") else "has an answer"
    body = (
        f"Question {number} on the decision board {event}. Pick it up by its number"
        " with the board skill. This notice is information and carries no answer."
    )
    subject = f"Decision board: question {number} {event}"
    send = [orca, "orchestration", "send", *route, "--to", target, *kind]
    return [*send, "--subject", subject, "--body", body, "--json"]


def _orca(command: list[str]) -> dict:
    result = subprocess.run(command, capture_output=True, timeout=ORCA_SECONDS, check=False)
    response = json.loads(result.stdout)
    valid = (
        result.returncode == 0
        and isinstance(response, dict)
        and response.get("ok") is True
        and isinstance(response.get("result"), dict)
    )
    if not valid:
        raise ValueError("Orca refused the request")
    return response["result"]


def send_notice(orca: str, item: dict) -> bool:
    try:
        receipt = _orca(notice(orca, item)).get("messageId")
        return isinstance(receipt, str) and bool(re.fullmatch(r"msg_[A-Za-z0-9_-]{1,128}", receipt))
    except OSError, ValueError, subprocess.SubprocessError:
        return False


def notify_once(settings: dict, retry_at: dict[int, float], lifetime: socket.socket) -> None:
    for item in service.call(settings, {"op": "pending"})["pending"]:
        if select.select([lifetime], [], [], 0)[0]:
            return
        number = int(item["number"])
        if retry_at.get(number, 0) > time.monotonic():
            continue
        if send_notice(settings["orca"], item):
            service.call(settings, {"op": "delivered", "number": number})
            retry_at.pop(number, None)
        else:
            retry_at[number] = time.monotonic() + RETRY_SECONDS
            print(f"decision-board: notice for question {number} failed", file=sys.stderr)


def notify_pending(settings: dict, connection: socket.socket) -> None:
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
