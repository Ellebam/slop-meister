"""Decision board SQLite store: bounded open questions and one answer each."""

import base64
from collections.abc import Callable
from contextlib import closing
from dataclasses import dataclass
import hashlib
import hmac
import json
from pathlib import Path
import secrets
import sqlite3
import time

from . import actions, answers, validation
from .actions import Refused
from .validation import FIELDS, validate_post

MAX_OPTIONS = validation.MAX_OPTIONS
address = validation.address
open_store = validation.open_store

MAX_QUESTIONS = 50
# The operator's removal, kept as an answer with an empty note for compatibility.
REMOVED = json.dumps({"removed": True, "note": ""})


@dataclass(frozen=True)
class ReadRequest:
    run: str
    number: object
    consume: bool = False
    expected: object = None
    # Two machines can run a bot of the same name, so the asking machine is part of the owner.
    environment: str = ""


@dataclass(frozen=True)
class Submission:
    number: int
    token: str
    fields: dict
    source: str | None = None


def _public(row: sqlite3.Row) -> dict:
    """A question as its asking agent may read it back, without the answer or the form token."""
    return {
        "number": row["number"],
        "state": {None: "open", REMOVED: "removed"}.get(row["answer"], "answered"),
        **{name: row[name] for name in FIELDS},
        "options": json.loads(row["options"]),
        **{name: value for name, value in json.loads(row["details"]).items() if name != "key"},
    }


def post(path: Path, owner: tuple[str, str], payload: tuple[object, str]) -> int:
    """Store a question, or return the number of the same question this Run already posted."""
    value, plot = payload
    question, details = validate_post(value, plot)
    # validate_post has refused anything but an object, this only narrows the type.
    shots = validation.images(value.get("images", []) if isinstance(value, dict) else [])
    # A dropped SSH session can hide a stored post, so the agent's repeat must not ask twice.
    digests = [hashlib.sha256(data).hexdigest() for _, data in shots]
    content = json.dumps(
        [*owner, question, details, *([digests] if digests else [])],
        sort_keys=True,
        separators=(",", ":"),
    )
    details["key"] = hashlib.sha256(content.encode()).hexdigest()
    with closing(open_store(path)) as store:
        store.execute("BEGIN IMMEDIATE")
        same = store.execute(
            # A removed question stays until its Run's pickup reports the removal.
            "SELECT number FROM question WHERE run = ? AND environment = ?"
            " AND json_extract(details, '$.key') = ?",
            (*owner, details["key"]),
        ).fetchone()
        if same is not None:
            store.execute("ROLLBACK")
            return int(same["number"])
        # Answered rows wait for their own Run's pickup and must not block new questions.
        if (
            store.execute("SELECT count(*) FROM question WHERE answer IS NULL").fetchone()[0]
            >= MAX_QUESTIONS
        ):
            store.execute("ROLLBACK")
            raise Refused(
                f"the board is full at {MAX_QUESTIONS} open questions, withdraw one first"
            )
        cursor = store.execute(
            "INSERT INTO question (run, environment, title, context, recommendation, options,"
            " token, posted, details) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
            (
                *owner,
                *(question[name] for name in FIELDS),
                json.dumps(question["options"]),
                secrets.token_urlsafe(24),
                int(time.time()),
                json.dumps(details),
            ),
        )
        number = cursor.lastrowid
        if number is None:
            raise sqlite3.Error("the board stored no question number")
        store.executemany(
            "INSERT INTO image (number, position, type, data) VALUES (?, ?, ?, ?)",
            [(number, n, kind, data) for n, (kind, data) in enumerate(shots, 1)],
        )
        store.execute("COMMIT")
        return number


OWNED = "number = ? AND run = ? AND environment = ?"


def _owned(store: sqlite3.Connection, owner: tuple[str, str], number: object) -> sqlite3.Row:
    if not isinstance(number, int) or isinstance(number, bool):
        raise Refused("name the question by its number")
    row = store.execute(f"SELECT * FROM question WHERE {OWNED}", (number, *owner)).fetchone()
    if row is None:
        raise Refused(f"no question {number} for this Run")
    return row


def _check_expect(result: dict, request: ReadRequest) -> None:
    if request.expected is not None and "actions" not in result:
        raise Refused(
            f"question {request.number} has no action buttons, pick it up without --expect"
        )
    if request.expected is not None:
        actions.expect_shape(result, request.expected)
    elif request.consume and result.get("approve_all"):
        raise Refused(f"question {request.number} offers Approve all, take it with an expect list")


def read(path: Path, request: ReadRequest) -> dict:
    """Optionally consume an answered question before returning it to a single reader."""
    with closing(open_store(path)) as store:
        if request.consume:
            store.execute("BEGIN IMMEDIATE")
        owner = (request.run, request.environment)
        row = _owned(store, owner, request.number)
        if row["answer"] == REMOVED:
            store.execute(f"DELETE FROM question WHERE {OWNED}", (request.number, *owner))
            store.commit()
            raise Refused(
                f"question {request.number} was removed from the board by the operator, drop it and"
                " post a new question only if it still needs an answer"
            )
        recorded = None if row["answer"] is None else json.loads(row["answer"])
        result = _public(row)
        _check_expect(result, request)
        if recorded is not None and recorded.get("type") == "action":
            recorded = actions.taken(result | {"answer": recorded}, request.expected)
        result = {**result, "answer": recorded}
        if request.consume and recorded is not None:
            store.execute(f"DELETE FROM question WHERE {OWNED}", (request.number, *owner))
            store.commit()
        return result


def remove(path: Path, run: str, number: object, environment: str = "") -> int:
    with closing(open_store(path)) as store:
        row = _owned(store, (run, environment), number)
        store.execute(f"DELETE FROM question WHERE {OWNED}", (number, run, environment))
    return row["number"]


def withdraw(path: Path, run: str, number: object, environment: str = "") -> int:
    """Remove an open or operator-removed question. An answered one stays for pickup."""
    with closing(open_store(path)) as store:
        row = _owned(store, (run, environment), number)
        cursor = store.execute(
            f"DELETE FROM question WHERE {OWNED} AND (answer IS NULL OR answer = ?)",
            (number, run, environment, REMOVED),
        )
    if not cursor.rowcount:
        raise Refused(f"question {number} has an answer, run pickup for it instead")
    return row["number"]


def listing(path: Path, run: str, environment: str = "") -> list[dict]:
    with closing(open_store(path)) as store:
        rows = store.execute(
            "SELECT * FROM question WHERE run = ? AND environment = ? ORDER BY number",
            (run, environment),
        )
        return [_public(row) for row in rows]


def opened(path: Path) -> list[dict]:
    """Each open question with its form token for the operator's data route, newest first."""
    with closing(open_store(path)) as store:
        rows = store.execute(
            "SELECT * FROM question WHERE answer IS NULL ORDER BY number DESC"
        ).fetchall()
        shots: dict[int, list[dict]] = {}
        for shot in store.execute(
            "SELECT number, position, type, length(data) AS bytes FROM image ORDER BY position"
        ):
            shots.setdefault(shot["number"], []).append(
                {name: shot[name] for name in ("position", "type", "bytes")}
            )
    shown = []
    for row in rows:
        details = json.loads(row["details"])
        shown.append(
            {
                **{name: row[name] for name in ("number", "token", "run", "environment")},
                "plot": details.get("plot", ""),
                **{name: row[name] for name in FIELDS},
                "options": json.loads(row["options"]),
                "input": details.get("input", {"type": "single"}),
                "table": details.get("table"),
                "actions": details.get("actions"),
                "approve_all": details.get("approve_all", False),
                "images": shots.get(row["number"], []),
                "posted": row["posted"],
            }
        )
    return shown


def image(path: Path, number: object, position: object) -> dict:
    """One screenshot of an open question for the operator's data route."""
    with closing(open_store(path)) as store:
        row = store.execute(
            "SELECT image.type, image.data FROM image JOIN question USING (number)"
            " WHERE number = ? AND position = ? AND answer IS NULL",
            (number, position),
        ).fetchone()
    if row is None:
        raise Refused(f"no image {position} on open question {number}")
    data = base64.b64encode(row["data"]).decode()
    return {"number": number, "position": position, "type": row["type"], "data": data}


def _first(path: Path, target: tuple[int, str], value: Callable[[sqlite3.Row], str]) -> str:
    """Store the first answer or removal only. Returns stored, taken, removed or gone."""
    number, token = target
    with closing(open_store(path)) as store:
        row = store.execute("SELECT * FROM question WHERE number = ?", (number,)).fetchone()
        if row is None:
            return "gone"
        if not hmac.compare_digest(row["token"].encode(), token.encode()):
            raise Refused("this form is out of date, reload the board")
        if row["answer"] is not None:
            return "removed" if row["answer"] == REMOVED else "taken"
        cursor = store.execute(
            "UPDATE question SET answer = ? WHERE number = ? AND answer IS NULL",
            (value(row), number),
        )
        if cursor.rowcount:
            return "stored"
        row = store.execute("SELECT answer FROM question WHERE number = ?", (number,)).fetchone()
        return "gone" if row is None else "removed" if row["answer"] == REMOVED else "taken"


def answer(path: Path, submission: Submission) -> str:
    def value(row: sqlite3.Row) -> str:
        answered = answers.parse(row, submission.fields, submission.source)
        return json.dumps(
            answered | ({"source": submission.source} if submission.source is not None else {})
        )

    return _first(path, (submission.number, submission.token), value)


def dismiss(path: Path, number: int, token: str) -> str:
    """The operator's removal of an open question from the board."""
    return _first(path, (number, token), lambda row: REMOVED)


def pending(path: Path) -> list[dict]:
    """Answered or removed questions whose asking Run has no delivered notice yet."""
    with closing(open_store(path)) as store:
        rows = store.execute(
            "SELECT number, run, environment, answer = ? AS removed FROM question"
            " WHERE answer IS NOT NULL AND notified = 0 ORDER BY number",
            (REMOVED,),
        )
        return [dict(row) for row in rows]


def delivered(path: Path, number: object) -> int:
    if not isinstance(number, int) or isinstance(number, bool):
        raise Refused("name the question by its number")
    with closing(open_store(path)) as store:
        store.execute("UPDATE question SET notified = 1 WHERE number = ?", (number,))
    return number
