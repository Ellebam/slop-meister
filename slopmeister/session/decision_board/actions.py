"""Board action buttons: one exact commit, push, merge or pull request write each.

The store builds every command from a fixed form, so a question cannot widen what a press approves.
"""

from .action_commands import SHAPES, Refused, command, field_text, line_text

MAX_ACTIONS = 3
# The press value of the one button that approves every action of an approve_all question.
ALL = "all"
MAX_BODY = 4000
# The local board stores "local" only when its actions setting allows buttons, see docs/board.md.
VERIFIED = ("phone", "mac", "local")
# Any process of the operator's account can press a local button, so a merge needs a device.
LOCAL_MERGE = "A merge button counts only from the operator's phone or Mac."
# Text sent as a body file, compared byte for byte with the file at pickup.
BODY_KINDS = ("pr-update", "pr-comment")
# Target keys per kind, and the label of the action's text, empty for no text.
KINDS = {
    "commit": ({"directory", "branch", "head", "tree"}, "Commit message"),
    "push": ({"directory", "remote", "branch", "head"}, ""),
    "merge": ({"forge", "repository", "pull_request", "branch", "head", "base"}, ""),
    "pr-update": (
        {"forge", "repository", "pull_request", "updated_at", "title", "body_file"},
        "New body",
    ),
    "pr-comment": ({"forge", "repository", "pull_request", "body_file"}, "Comment"),
}


def _text(value: object, kind: str, target: dict) -> str:
    text_name = KINDS[kind][1]
    if not text_name:
        if value:
            raise Refused(f"a {kind} action takes no text")
        return ""
    if kind == "commit":
        return line_text(value, (text_name.lower(), MAX_BODY))
    # An empty new body keeps an empty description when only the title changes.
    text = field_text(value, (text_name.lower(), MAX_BODY), required=kind != "pr-update")
    if kind in BODY_KINDS:
        # The forge receives the file unchanged, so the approved text keeps every byte.
        text = value
    # GitLab runs a line starting with a slash as a quick action, such as /merge.
    lines = text.splitlines()
    if target.get("forge") == "gitlab" and any(line.lstrip().startswith("/") for line in lines):
        raise Refused("GitLab text must not start a line with /, a quick action")
    return text


def _action(value: object) -> dict:
    if not isinstance(value, dict) or not {"kind", "target"} <= set(value) <= {
        "kind",
        "target",
        "text",
    }:
        raise Refused("an action has kind, target and text only")
    kind = value["kind"]
    if not isinstance(kind, str) or kind not in KINDS:
        raise Refused(f"action kinds are {', '.join(KINDS)}")
    keys = KINDS[kind][0]
    target = value["target"]
    if not isinstance(target, dict) or set(target) != keys:
        raise Refused(f"a {kind} target has exactly {', '.join(sorted(keys))}")
    target = {name: SHAPES[name](target[name]) for name in sorted(keys)}
    if target.get("forge") == "github" and target["repository"].count("/") != 2:
        raise Refused("a GitHub repository is host/owner/name")
    action = {"kind": kind, "target": target, "text": _text(value.get("text", ""), kind, target)}
    return action | {"command": command(action)}


def actions(value: object, has_options: bool) -> list[dict]:
    """Validate a question's actions and add the command each press approves."""
    if has_options:
        raise Refused("a question has either options or actions")
    if not isinstance(value, list) or not 1 <= len(value) <= MAX_ACTIONS:
        raise Refused(f"actions must be a list of one to {MAX_ACTIONS}")
    return [_action(item) for item in value]


def answer(press: tuple[int | None, bool], note: str, source: str | None) -> dict:
    """A press of one action or of all, or a note only. An unverified press is never stored."""
    value, every = press
    if (value is not None or every) and source not in VERIFIED:
        raise Refused("A button press counts only from the operator's phone, Mac or local board.")
    if value is None and not every and not note:
        raise Refused("Press an action button or write a note, then send again.")
    return {"type": "action", "value": value, "note": note} | ({"all": True} if every else {})


def expect_shape(question: dict, expected: object) -> None:
    """Refuse an expect file of the wrong shape before the take consumes the press."""
    if not question.get("approve_all"):
        if not isinstance(expected, dict):
            raise Refused("the expect file holds one action object")
        return
    count = len(question["actions"])
    bad = (
        not isinstance(expected, list)
        or len(expected) != count
        or any(entry is not None and not isinstance(entry, dict) for entry in expected)
    )
    if bad:
        raise Refused(f"the expect file holds a list of {count} action objects or null")


def _refusal(action: dict, entry: dict | None, source: object) -> str:
    """Why one pressed action is refused, or an empty string when it matches its fresh read."""
    if action["kind"] == "merge" and source == "local":
        return LOCAL_MERGE
    if entry is None:
        return "the pressed action has no fresh read"
    # A fresh read of an action without text may leave the text out.
    if any(({"text": ""} | entry).get(key) != action[key] for key in ("kind", "target", "text")):
        return "the pressed action differs from the fresh read"
    return ""


def _match_pressed(question: dict, pressed: list[int], expected: object) -> tuple[list, list[dict]]:
    matched, refused = [], []
    source = question["answer"].get("source")
    for position in pressed:
        entry = expected[position - 1] if isinstance(expected, list) else expected
        action = question["actions"][position - 1]
        reason = _refusal(action, entry, source)
        if reason:
            refused.append({"action": position, "reason": reason})
        else:
            matched.append((position, action))
    return matched, refused


def approve(question: dict, expected: object) -> tuple[list, list[dict], str]:
    """Each pressed position whose action equals its fresh read, the refused ones, and why none."""
    recorded = question.get("answer") or {}
    every = list(range(1, len(question["actions"]) + 1))
    pressed = every if recorded.get("all") else [recorded["value"]] if recorded.get("value") else []
    if expected is None:
        return [], [], "an action answer approves only through pickup --once --expect"
    if recorded.get("source") not in VERIFIED:
        return [], [], "the answer has no verified phone, Mac or local source"
    if not pressed:
        return [], [], "no action button was pressed"
    matched, refused = _match_pressed(question, pressed, expected)
    return matched, refused, ""


def taken(question: dict, expected: object) -> dict:
    """An action answer as the take returns it: the matched actions, or none and why."""
    matched, refused, reason = approve(question, expected)
    result = {"type": "action", "note": question["answer"]["note"]}
    if question.get("approve_all"):
        found = [{"action": position} | action for position, action in matched]
        result |= {"matched": found, "refused": refused}
    else:
        reason = reason or (refused[0]["reason"] if refused else "")
        result["matched"] = matched[0][1] if matched else None
    return result | ({"reason": reason} if reason else {})
