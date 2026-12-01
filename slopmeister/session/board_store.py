"""Decision board SQLite store: bounded open questions and one answer each, see docs/board.md."""

from contextlib import closing
import hmac
import json
from pathlib import Path
import re
import secrets
import sqlite3
import time

from slopmeister.session import board_actions

# The actions module is the leaf, so it owns the shared refusal and text check.
from slopmeister.session.board_actions import Refused
from slopmeister.session.board_actions import field_text as _text
from slopmeister.session.remote_ssh import ALIAS as PLOT_NAME

# A bot has no Run with a terminal coordinator, so Orca mail reaches it by its bot address.
RUN = re.compile(r"run_[0-9a-f]{6,40}|bot:[A-Za-z][A-Za-z0-9_-]{0,63}")
ENVIRONMENT = re.compile(r"(?:[a-z0-9][a-z0-9-]{0,31})?")
MAX_QUESTIONS = 50
MAX_OPTIONS = 6
MAX_ANSWER = 4000
# Characters per question field. The request byte limit of the sockets bounds the total.
FIELDS = {"title": 200, "context": 4000, "recommendation": 1000}
MAX_OPTION = 300
BUSY_SECONDS = 5
# A bot's name is unique only on its own machine, so the machine's alias completes the owner.
OWNED = "number = ? AND run = ? AND environment = ?"
# AUTOINCREMENT keeps a removed question's number from being issued again.
SCHEMA = """
CREATE TABLE IF NOT EXISTS question (
    number INTEGER PRIMARY KEY AUTOINCREMENT,
    run TEXT NOT NULL,
    environment TEXT NOT NULL,
    title TEXT NOT NULL,
    context TEXT NOT NULL,
    recommendation TEXT NOT NULL,
    options TEXT NOT NULL,
    token TEXT NOT NULL,
    posted INTEGER NOT NULL,
    answer TEXT,
    details TEXT NOT NULL DEFAULT '{}',
    notified INTEGER NOT NULL DEFAULT 0
)
"""


def _open(path: Path) -> sqlite3.Connection:
    store = sqlite3.connect(path, timeout=BUSY_SECONDS, isolation_level=None)
    store.row_factory = sqlite3.Row
    store.execute(SCHEMA)
    if not store.execute(
        "SELECT 1 FROM pragma_table_info('question') WHERE name='details'"
    ).fetchone():
        with store, closing(store.cursor()) as cursor:
            cursor.execute("BEGIN IMMEDIATE")
            if "details" not in {
                row["name"] for row in cursor.execute("PRAGMA table_info(question)")
            }:
                cursor.execute("ALTER TABLE question ADD COLUMN details TEXT NOT NULL DEFAULT '{}'")
            cursor.execute("COMMIT")
    return store


def address(run: object, environment: object = "") -> tuple[str, str]:
    """The asking Run and the Orca environment that reaches it from the board's host."""
    if not isinstance(run, str) or not RUN.fullmatch(run):
        raise Refused("name the asking Orca Run as run_<id>, or a bot as bot:<name>")
    if not isinstance(environment, str) or not ENVIRONMENT.fullmatch(environment):
        raise Refused("the Orca environment must be a short lower-case alias")
    return run, environment


def _input(value: object, count: int) -> dict:
    if not isinstance(value, dict):
        raise Refused("input must describe one answer type")
    kind = value.get("type")
    if kind in ("multiple", "rank"):
        if set(value) != {"type"} or count < 2:
            raise Refused("multiple and rank need at least two options and only an input type")
    elif kind in ("number", "range"):
        if set(value) != {"type", "min", "max"} or count:
            raise Refused("sliders need min and max and take no options")
        low, high = value["min"], value["max"]
        if type(low) is not int or type(high) is not int:
            raise Refused("slider limits must be whole numbers")
        if not (-1_000_000 <= low < high <= 1_000_000 and high - low <= 100):
            raise Refused("slider limits must be within one million and at most 100 units apart")
    else:
        raise Refused("unknown input type")
    return value


def _table(value: object) -> dict:
    if not isinstance(value, dict) or set(value) != {"headers", "rows"}:
        raise Refused("a table needs headers and rows")
    headers, rows = value["headers"], value["rows"]
    if not isinstance(headers, list) or not 1 <= len(headers) <= 4:
        raise Refused("a table needs one to four columns")
    if not isinstance(rows, list) or not 1 <= len(rows) <= 6:
        raise Refused("a table needs one to six rows")
    if any(not isinstance(row, list) or len(row) != len(headers) for row in rows):
        raise Refused("each row must match the headers")
    return {
        "headers": [_text(cell, "column", 200) for cell in headers],
        "rows": [[_text(cell, "cell", 200, required=False) for cell in row] for row in rows],
    }


def _question(value: object) -> dict:
    if not isinstance(value, dict) or set(value) - {
        *FIELDS,
        "options",
        "input",
        "table",
        "actions",
        "approve_all",
    }:
        raise Refused("unknown question field or invalid question object")
    options = value.get("options", [])
    if not isinstance(options, list) or len(options) > MAX_OPTIONS:
        raise Refused(f"options must be a list of at most {MAX_OPTIONS} texts")
    question = {
        name: _text(value.get(name, ""), name, limit, required=name == "title")
        for name, limit in FIELDS.items()
    }
    question["options"] = [_text(option, "an option", MAX_OPTION) for option in options]
    return question


def _public(row: sqlite3.Row) -> dict:
    """A question as its asking agent may read it back, without the answer or the form token."""
    return {
        "number": row["number"],
        "state": "open" if row["answer"] is None else "answered",
        **{name: row[name] for name in FIELDS},
        "options": json.loads(row["options"]),
        **json.loads(row["details"]),
    }


def _approve_all(flag: object, listed: list[dict]) -> bool:
    if flag is not True or len(listed) < 2:
        raise Refused("approve_all is true and needs two or three actions")
    # One press approves each shown action once, so equal actions would run one command twice.
    if len({json.dumps(action, sort_keys=True) for action in listed}) < len(listed):
        raise Refused("approve_all needs distinct actions")
    return True


def post(path: Path, owner: tuple[str, str], value: object, plot: str = "") -> int:
    question = _question(value)
    if not isinstance(plot, str) or (plot and not PLOT_NAME.fullmatch(plot)):
        raise Refused("plot must be a declared plot name")
    details = {"plot": plot} if plot else {}
    if "input" in value:
        details["input"] = _input(value["input"], len(question["options"]))
    if "table" in value:
        details["table"] = _table(value["table"])
    if "actions" in value:
        if "input" in value:
            raise Refused("a question has either an input type or actions")
        details["actions"] = board_actions.actions(value["actions"], bool(question["options"]))
    if "approve_all" in value:
        details["approve_all"] = _approve_all(value["approve_all"], details.get("actions", []))
    with closing(_open(path)) as store:
        store.execute("BEGIN IMMEDIATE")
        # Answered rows wait for their own Run's pickup and must not block new questions.
        open_count = "SELECT count(*) FROM question WHERE answer IS NULL"
        if store.execute(open_count).fetchone()[0] >= MAX_QUESTIONS:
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
        store.execute("COMMIT")
        return cursor.lastrowid


def _owned(store: sqlite3.Connection, owner: tuple[str, str], number: object) -> sqlite3.Row:
    if not isinstance(number, int) or isinstance(number, bool):
        raise Refused("name the question by its number")
    row = store.execute(f"SELECT * FROM question WHERE {OWNED}", (number, *owner)).fetchone()
    if row is None:
        raise Refused(f"no question {number} for this Run")
    return row


def read(
    path: Path,
    owner: tuple[str, str],
    number: object,
    *,
    consume: bool = False,
    expected: object = None,
) -> dict:
    """Optionally consume an answered question before returning it to a single reader.

    An action answer shows its press only as the action that equals `expected` in a consuming take.
    """
    with closing(_open(path)) as store:
        if consume:
            store.execute("BEGIN IMMEDIATE")
        row = _owned(store, owner, number)
        answer = None if row["answer"] is None else json.loads(row["answer"])
        result = _public(row)
        if expected is not None and "actions" not in result:
            raise Refused(f"question {number} has no action buttons, pick it up without --expect")
        if expected is not None:
            board_actions.expect_shape(result, expected)
        elif consume and result.get("approve_all"):
            # A take without the list would consume a batch press and approve none of it.
            raise Refused(f"question {number} offers Approve all, take it with an expect list")
        if answer is not None and answer.get("type") == "action":
            # Only the take passes an expect file, every other read shows no press and no source.
            answer = board_actions.taken(result | {"answer": answer}, expected)
        result = {**result, "answer": answer}
        if consume and answer is not None:
            store.execute(f"DELETE FROM question WHERE {OWNED}", (number, *owner))
            store.commit()
        return result


def remove(path: Path, owner: tuple[str, str], number: object) -> int:
    with closing(_open(path)) as store:
        _owned(store, owner, number)
        store.execute(f"DELETE FROM question WHERE {OWNED}", (number, *owner))
    return number


def withdraw(path: Path, owner: tuple[str, str], number: object) -> int:
    """Remove an open question. An answered one stays for pickup, see docs/board.md."""
    with closing(_open(path)) as store:
        _owned(store, owner, number)
        # One conditional delete: an answer stored after the ownership check still wins.
        cursor = store.execute(
            f"DELETE FROM question WHERE {OWNED} AND answer IS NULL", (number, *owner)
        )
    if not cursor.rowcount:
        raise Refused(f"question {number} has an answer, run pickup for it instead")
    return number


def listing(path: Path, owner: tuple[str, str]) -> list[dict]:
    with closing(_open(path)) as store:
        rows = store.execute(
            "SELECT * FROM question WHERE run = ? AND environment = ? ORDER BY number", owner
        )
        return [_public(row) for row in rows]


def board(path: Path) -> list[sqlite3.Row]:
    """Every stored question for the operator's page, newest first."""
    with closing(_open(path)) as store:
        return store.execute("SELECT * FROM question ORDER BY number DESC").fetchall()


def _one(fields: dict, name: str) -> str:
    values = fields.get(name, [""])
    if len(values) != 1:
        raise Refused(f"{name} may appear only once")
    return values[0]


def _integer(value: str, low: int, high: int) -> int:
    if not re.fullmatch(r"-?[0-9]{1,7}", value) or not low <= int(value) <= high:
        raise Refused("that value is outside the question's limits")
    return int(value)


def _choices(kind: str, values: list[str], count: int) -> list[int] | None:
    if len(values) > count:
        raise Refused("too many options")
    if not values or (kind == "rank" and len(values) == count and not any(values)):
        return None
    if kind == "rank" and not all(values):
        raise Refused("Choose an option for every rank, or leave all the ranks empty.")
    result = [_integer(value, 1, count) for value in values]
    if len(set(result)) != len(result):
        raise Refused("Each option can be chosen only once. Two ranks use the same option.")
    if kind == "rank" and len(result) != count:
        raise Refused("rank every option once")
    return result if kind == "rank" else sorted(result)


def _slider(spec: dict, fields: dict) -> int | list[int] | None:
    kind = spec["type"]
    values = [_integer(v, spec["min"], spec["max"]) for v in fields.get("value", [])]
    if len(values) != (1 if kind == "number" else 2):
        raise Refused("send each slider value once")
    if values != sorted(values):
        raise Refused("The lower value must not be above the upper value.")
    use = _one(fields, "use")
    if use not in ("yes", ""):
        raise Refused("invalid slider selection")
    if not use:
        return None
    return values[0] if kind == "number" else values


# What a send with nothing chosen and no note lacks, by question kind.
MISSING = {
    None: "Choose an option or write an answer, then send again.",
    "multiple": "Tick at least one option or write an answer, then send again.",
    "rank": "Rank every option or write an answer, then send again.",
    "number": "Move the slider and tick Use this selection, or write an answer, then send again.",
    "range": "Move the sliders and tick Use this selection, or write an answer, then send again.",
}


def _answer(row: sqlite3.Row, fields: dict, source: str | None) -> dict:
    options = json.loads(row["options"])
    details = json.loads(row["details"])
    spec = details.get("input", {})
    kind = spec.get("type")
    slider = kind in ("number", "range")
    allowed = {"value", "use"} if slider else {"value"} if kind else {"choice", "agree"}
    if "actions" in details:
        allowed = {"action"}
    if fields.keys() - allowed - {"note"}:
        raise Refused("unexpected field for this question")
    note = _text(_one(fields, "note"), "the answer", MAX_ANSWER, required=False)
    if "actions" in details:
        raw = _one(fields, "action")
        if raw == board_actions.ALL and details.get("approve_all"):
            return board_actions.answer(None, note, source, every=True)
        value = _integer(raw, 1, len(details["actions"])) if raw else None
        return board_actions.answer(value, note, source)
    if kind:
        value = (
            _slider(spec, fields)
            if slider
            else _choices(kind, fields.get("value", []), len(options))
        )
        answer = {"type": kind, "value": value, "note": note}
    else:
        # Agree is the first option, whatever option is also selected in the form.
        raw = "1" if _one(fields, "agree") else _one(fields, "choice")
        value = _integer(raw, 1, len(options)) if raw else None
        answer = {"choice": value, "option": options[value - 1] if value else None, "note": note}
    if value is None and not note:
        raise Refused(MISSING.get(kind, MISSING[None]))
    return answer


def answer(path: Path, number: int, token: str, fields: dict, *, source: str | None = None) -> str:
    """Store the first answer only. Returns stored, taken or gone."""
    with closing(_open(path)) as store:
        row = store.execute("SELECT * FROM question WHERE number = ?", (number,)).fetchone()
        if row is None:
            return "gone"
        if not hmac.compare_digest(row["token"].encode(), token.encode()):
            raise Refused("this form is out of date, reload the board")
        if row["answer"] is not None:
            return "taken"
        value = _answer(row, fields, source)
        if source is not None:
            value["source"] = source
        # One conditional update decides between two submits: the second matches no row.
        cursor = store.execute(
            "UPDATE question SET answer = ? WHERE number = ? AND answer IS NULL",
            (json.dumps(value), number),
        )
        if cursor.rowcount:
            return "stored"
        # A withdrawal or pickup after the read also matches no row, and that is no second answer.
        row = store.execute("SELECT 1 FROM question WHERE number = ?", (number,)).fetchone()
        return "taken" if row else "gone"


def pending(path: Path) -> list[dict]:
    """Answered questions whose asking Run has no delivered notice yet."""
    with closing(_open(path)) as store:
        rows = store.execute(
            "SELECT number, run, environment FROM question"
            " WHERE answer IS NOT NULL AND notified = 0 ORDER BY number"
        )
        return [dict(row) for row in rows]


def delivered(path: Path, number: object) -> int:
    if not isinstance(number, int):
        raise Refused("name the question by its number")
    with closing(_open(path)) as store:
        store.execute("UPDATE question SET notified = 1 WHERE number = ?", (number,))
    return number
