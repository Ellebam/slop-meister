"""Question payload validation for the decision board store."""

import base64
import binascii
from contextlib import closing
import json
from pathlib import Path
import re
import sqlite3
import zlib

from . import actions
from .actions import Refused, field_text

# A bot has no Run with a terminal coordinator, so Orca mail reaches it by its bot address.
RUN = re.compile(r"run_[0-9a-f]{6,40}|bot:[A-Za-z0-9][A-Za-z0-9_-]{0,63}")
ENVIRONMENT = re.compile(r"(?:[a-z0-9][a-z0-9-]{0,31})?")
PLOT_NAME = re.compile(r"[a-z0-9][a-z0-9-]*")
MAX_OPTIONS = 6
MAX_OPTION = 300
BUSY_SECONDS = 5
# Characters per question field. The request byte limit of the sockets bounds the total.
FIELDS = {"title": 200, "context": 4000, "recommendation": 1000}
ALLOWED_KEYS = {*FIELDS, "options", "input", "table", "actions", "approve_all", "images"}
MAX_IMAGES = 4
MAX_IMAGE_BYTES = 1024 * 1024
PNG_SIGNATURE = b"\x89PNG\r\n\x1a\n"
# Start-of-frame markers of baseline, extended and progressive JPEG, which browsers decode.
JPEG_FRAMES = {0xC0, 0xC1, 0xC2}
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
# The triggers live in the store file, so a rolled-back older board also drops a closed
# question's screenshots in the same statement.
IMAGE_SCHEMA = """
CREATE TABLE IF NOT EXISTS image (
    number INTEGER NOT NULL,
    position INTEGER NOT NULL,
    type TEXT NOT NULL,
    data BLOB NOT NULL,
    PRIMARY KEY (number, position)
);
CREATE TRIGGER IF NOT EXISTS image_removed AFTER DELETE ON question
BEGIN DELETE FROM image WHERE number = OLD.number; END;
CREATE TRIGGER IF NOT EXISTS image_closed AFTER UPDATE OF answer ON question
WHEN NEW.answer IS NOT NULL BEGIN DELETE FROM image WHERE number = NEW.number; END;
"""


def open_store(path: Path) -> sqlite3.Connection:
    store = sqlite3.connect(path, timeout=BUSY_SECONDS, isolation_level=None)
    store.row_factory = sqlite3.Row
    store.execute(SCHEMA)
    has_details = store.execute(
        "SELECT 1 FROM pragma_table_info('question') WHERE name='details'"
    ).fetchone()
    if not has_details:
        with store, closing(store.cursor()) as cursor:
            cursor.execute("BEGIN IMMEDIATE")
            names = {row["name"] for row in cursor.execute("PRAGMA table_info(question)")}
            if "details" not in names:
                cursor.execute("ALTER TABLE question ADD COLUMN details TEXT NOT NULL DEFAULT '{}'")
            cursor.execute("COMMIT")
    store.executescript(IMAGE_SCHEMA)
    return store


def _png(data: bytes) -> bool:
    """Whole chunks with their checksums, the header first, pixel data and the end chunk last."""
    at, kinds = len(PNG_SIGNATURE), []
    while at + 12 <= len(data):
        end = at + 12 + int.from_bytes(data[at : at + 4])
        if end > len(data) or zlib.crc32(data[at + 4 : end - 4]).to_bytes(4) != data[end - 4 : end]:
            return False
        kinds.append(data[at + 4 : at + 8])
        at = end
    return (
        at == len(data) and kinds[:1] == [b"IHDR"] and kinds[-1:] == [b"IEND"] and b"IDAT" in kinds
    )


def _jpeg(data: bytes) -> bool:
    """Whole marker segments up to the scan, a frame header before it, scan data and the end."""
    at, frame = 2, False
    while at + 4 <= len(data) and data[at] == 0xFF:
        marker, end = data[at + 1], at + 2 + int.from_bytes(data[at + 2 : at + 4])
        if marker == 0xDA:
            return frame and end + 2 < len(data) and data.endswith(b"\xff\xd9")
        frame = frame or marker in JPEG_FRAMES
        at = end
    return False


def image_type(data: bytes) -> str:
    """Name a complete PNG or JPEG. Other types, such as SVG with script, never reach a page."""
    if data.startswith(PNG_SIGNATURE) and _png(data):
        return "image/png"
    if data.startswith(b"\xff\xd8") and _jpeg(data):
        return "image/jpeg"
    raise Refused("each image must be a complete PNG or JPEG file")


def images(value: object) -> list[tuple[str, bytes]]:
    """Decode a question's screenshots as (type, bytes), in their posted order."""
    if not isinstance(value, list) or len(value) > MAX_IMAGES:
        raise Refused(f"images must be a list of at most {MAX_IMAGES} base64 files")
    shown = []
    for item in value:
        if not isinstance(item, str) or len(item) > 4 * -(-MAX_IMAGE_BYTES // 3):
            raise Refused("each image must be base64 text of at most 1 MiB")
        try:
            data = base64.b64decode(item, validate=True)
        except binascii.Error:
            raise Refused("each image must be base64 text of at most 1 MiB") from None
        if len(data) > MAX_IMAGE_BYTES:
            raise Refused("each image must be base64 text of at most 1 MiB")
        shown.append((image_type(data), data))
    return shown


def address(run: object, environment: object = "") -> tuple[str, str]:
    """The asking Run and the Orca environment that reaches it from the board's host."""
    if not isinstance(run, str) or not RUN.fullmatch(run):
        raise Refused("name the asking Orca Run as run_<id>, or a bot as bot:<name>")
    if not isinstance(environment, str) or not ENVIRONMENT.fullmatch(environment):
        raise Refused("the Orca environment must be a short lower-case alias")
    return run, environment


def _input_spec(value: object, count: int) -> dict:
    if not isinstance(value, dict):
        raise Refused("input must describe one answer type")
    kind = value.get("type")
    if kind in ("multiple", "rank"):
        if set(value) != {"type"} or count < 2:
            raise Refused("multiple and rank need at least two options and only an input type")
        return value
    if kind not in ("number", "range"):
        raise Refused("unknown input type")
    if set(value) != {"type", "min", "max"} or count:
        raise Refused("sliders need min and max and take no options")
    low, high = value["min"], value["max"]
    if type(low) is not int or type(high) is not int:
        raise Refused("slider limits must be whole numbers")
    if not (-1_000_000 <= low < high <= 1_000_000 and high - low <= 100):
        raise Refused("slider limits must be within one million and at most 100 units apart")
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
        "headers": [field_text(cell, ("column", 200)) for cell in headers],
        "rows": [[field_text(cell, ("cell", 200), required=False) for cell in row] for row in rows],
    }


def _approve_all(flag: object, listed: list[dict]) -> bool:
    if flag is not True or len(listed) < 2:
        raise Refused("approve_all is true and needs two or three actions")
    # One press approves each shown action once, so equal actions would run one command twice.
    if len({json.dumps(action, sort_keys=True) for action in listed}) < len(listed):
        raise Refused("approve_all needs distinct actions")
    return True


def _base_question(value: dict) -> dict:
    options = value.get("options", [])
    if not isinstance(options, list) or len(options) > MAX_OPTIONS:
        raise Refused(f"options must be a list of at most {MAX_OPTIONS} texts")
    question: dict[str, object] = {
        name: field_text(value.get(name, ""), (name, limit), required=name == "title")
        for name, limit in FIELDS.items()
    }
    question["options"] = [field_text(option, ("an option", MAX_OPTION)) for option in options]
    return question


def validate_post(value: object, plot: str = "") -> tuple[dict, dict]:
    """Validate one question payload and return normalized base fields and details."""
    if not isinstance(value, dict) or set(value) - ALLOWED_KEYS:
        raise Refused("unknown question field or invalid question object")
    question = _base_question(value)
    if not isinstance(plot, str) or (plot and not PLOT_NAME.fullmatch(plot)):
        raise Refused("plot must be a declared plot name")
    details: dict = {"plot": plot} if plot else {}
    if "input" in value:
        details["input"] = _input_spec(value["input"], len(question["options"]))
    if "table" in value:
        details["table"] = _table(value["table"])
    if "actions" in value:
        if "input" in value:
            raise Refused("a question has either an input type or actions")
        details["actions"] = actions.actions(value["actions"], bool(question["options"]))
    if "approve_all" in value:
        details["approve_all"] = _approve_all(value["approve_all"], details.get("actions", []))
    return question, details
