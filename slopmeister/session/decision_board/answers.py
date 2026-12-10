"""Parse the operator's submitted form into the answer the board stores."""

import json
import re
import sqlite3

from . import actions
from .actions import Refused, field_text

MAX_ANSWER = 4000
MISSING = {
    None: "Choose an option or write an answer, then send again.",
    "multiple": "Tick at least one option or write an answer, then send again.",
    "rank": "Rank every option or write an answer, then send again.",
    "number": "Move the slider and tick Use this selection, or write an answer, then send again.",
    "range": "Move the sliders and tick Use this selection, or write an answer, then send again.",
}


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
    values = [_integer(value, spec["min"], spec["max"]) for value in fields.get("value", [])]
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


def _parse_action(details: dict, fields: dict, meta: tuple[str, str | None]) -> dict:
    note, source = meta
    raw = _one(fields, "action")
    if raw == actions.ALL and details.get("approve_all"):
        if source == "local" and any(a["kind"] == "merge" for a in details["actions"]):
            raise Refused(actions.LOCAL_MERGE)
        return actions.answer((None, True), note, source)
    value = _integer(raw, 1, len(details["actions"])) if raw else None
    if value and source == "local" and details["actions"][value - 1]["kind"] == "merge":
        raise Refused(actions.LOCAL_MERGE)
    return actions.answer((value, False), note, source)


def _parse_choice(row: sqlite3.Row, fields: dict, note: str) -> dict:
    options = json.loads(row["options"])
    spec = json.loads(row["details"]).get("input", {})
    kind = spec.get("type")
    if kind:
        slider = kind in ("number", "range")
        value = (
            _slider(spec, fields)
            if slider
            else _choices(kind, fields.get("value", []), len(options))
        )
        result = {"type": kind, "value": value, "note": note}
    else:
        raw = _one(fields, "choice")
        value = _integer(raw, 1, len(options)) if raw else None
        result = {"choice": value, "option": options[value - 1] if value else None, "note": note}
    if value is None and not note:
        raise Refused(MISSING.get(kind, MISSING[None]))
    return result


def parse(row: sqlite3.Row, fields: dict, source: str | None) -> dict:
    """The stored answer for one submitted form, or Refused with what the operator must fix."""
    details = json.loads(row["details"])
    kind = details.get("input", {}).get("type")
    allowed = (
        {"action"}
        if "actions" in details
        else {"value", "use"}
        if kind in ("number", "range")
        else {"value"}
        if kind
        else {"choice"}
    )
    if fields.keys() - allowed - {"note"}:
        raise Refused("unexpected field for this question")
    note = field_text(_one(fields, "note"), ("the answer", MAX_ANSWER), required=False)
    if "actions" in details:
        return _parse_action(details, fields, (note, source))
    return _parse_choice(row, fields, note)
