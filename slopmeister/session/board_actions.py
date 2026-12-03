"""Board action buttons: one exact commit, push, merge or pull request write each, docs/board.md.

The store builds every command from a fixed form, so a question cannot widen what a press approves.
"""

import os
from pathlib import Path
import re
import shlex
import stat

from slopmeister.session import remote_ssh

MAX_ACTIONS = 3
# The press value of the one button that approves every action of an approve_all question.
ALL = "all"
MAX_BODY = 4000
MAX_PATH = 1024
VERIFIED = ("phone", "mac")
COMMIT = re.compile(r"[0-9a-f]{40}|[0-9a-f]{64}")
# A host, then owner and name on GitHub, or group path and project on GitLab.
REPOSITORY = re.compile(
    r"[a-z0-9][a-z0-9.-]{0,252}(?::[0-9]{1,5})?(?:/[A-Za-z0-9_.-]{1,100}){2,20}"
)
# The single push URL of origin, without a password, as `git remote get-url --push --all` prints it.
REMOTE = re.compile(
    r"(?:https://|ssh://[A-Za-z0-9._-]{1,64}@)[a-z0-9.-]{1,253}(?::[0-9]{1,5})?/[A-Za-z0-9._~/-]{1,400}"
    r"|[A-Za-z0-9._-]{1,64}@[a-z0-9.-]{1,253}:[A-Za-z0-9._~/-]{1,400}"
)
BRANCH = re.compile(r"[A-Za-z0-9][A-Za-z0-9._/-]{0,199}")
UPDATED = re.compile(r"[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}(?:\.[0-9]{1,9})?Z")
FORGES = ("github", "gitlab")
# The session's fixed deliver helper, delivered in both tool trees, so a push keeps its checks.
SHIP = Path(".claude", "skills", "deliver", "scripts", "deliver.py")
# Sessions launched before the skill was renamed from ship still hold the helper at this path.
LEGACY_SHIP = Path(".claude", "skills", "ship", "scripts", "ship.py")
# Text sent as a body file, compared byte for byte with the file at pickup.
BODY_KINDS = ("pr-update", "pr-comment")
# Target keys per kind, and the label of the action's text, empty for no text.
# `branch` is the branch the action changes, for a merge the pull request's base branch.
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
NAMES = {
    "commit": "commit",
    "push": "push",
    "merge": "merge",
    "pr-update": "pull request update",
    "pr-comment": "pull request comment",
}


class Refused(ValueError):
    """A request the board declines, with a message safe to show the caller."""


def field_text(value: object, name: str, limit: int, required: bool = True) -> str:
    """Stripped text within its limit, the board's one check for every text field."""
    if not isinstance(value, str) or len(value) > limit or "\x00" in value:
        raise Refused(f"{name} must be text of at most {limit} characters")
    try:
        value.encode("utf-8")
    except UnicodeEncodeError:
        raise Refused(f"{name} must be valid Unicode text") from None
    value = value.strip()
    if required and not value:
        raise Refused(f"{name} must not be empty")
    return value


def _branch(value: object) -> str:
    if (
        not isinstance(value, str)
        or not BRANCH.fullmatch(value)
        or ".." in value
        or "//" in value
        or value.endswith((".lock", "/", "."))
    ):
        raise Refused("a branch must be a plain branch name")
    return value


def _path(value: object) -> str:
    if (
        not isinstance(value, str)
        or not value.startswith("/")
        or len(value) > MAX_PATH
        or os.path.normpath(value) != value
        or any(ord(character) < 32 for character in value)
        or not value.isprintable()
    ):
        raise Refused("a directory or body file must be a normalized absolute path")
    return value


def _match(pattern: re.Pattern, what: str):
    def check(value: object) -> str:
        if not isinstance(value, str) or not pattern.fullmatch(value):
            raise Refused(f"{what} has an invalid form")
        return value

    return check


def _forge(value: object) -> str:
    if value not in FORGES:
        raise Refused(f"a forge is {' or '.join(FORGES)}")
    return value


def _repository(value: object) -> str:
    parts = value.split("/") if isinstance(value, str) else []
    if not isinstance(value, str) or not REPOSITORY.fullmatch(value) or {".", ".."} & set(parts):
        raise Refused("a repository is host/owner/name or host/group/project")
    return value


def _number(value: object) -> int:
    if type(value) is not int or not 1 <= value <= 10**9:
        raise Refused("a pull request is a positive number")
    return value


def _line(value: object, name: str, limit: int) -> str:
    """One line kept exactly, because pickup compares the unchanged text with it."""
    line = field_text(value, name, limit)
    if line.splitlines() != [line] or line != value:
        raise Refused(f"{name} is one line without surrounding space")
    return line


def _title(value: object) -> str:
    return _line(value, "a pull request title", 256)


SHAPES = {
    "directory": _path,
    "body_file": _path,
    "branch": _branch,
    "base": _match(COMMIT, "a base commit"),
    "head": _match(COMMIT, "a commit"),
    "tree": _match(COMMIT, "a tree"),
    "remote": _match(REMOTE, "a push URL"),
    "forge": _forge,
    "repository": _repository,
    "pull_request": _number,
    "updated_at": _match(UPDATED, "a pull request timestamp in UTC"),
    "title": _title,
}


def _git(action: dict) -> list[str]:
    directory = action["target"]["directory"]
    if action["kind"] == "commit":
        return ["git", "-C", directory, "commit", "--message", action["text"]]
    # The helper pushes HEAD to the branch recorded at launch, which the fresh read binds.
    legacy = Path(directory, LEGACY_SHIP).is_file() and not Path(directory, SHIP).is_file()
    helper = LEGACY_SHIP if legacy else SHIP
    return ["python3", f"{directory}/{helper}", "--push-only", "--cwd", directory]


def _gitlab(action: dict) -> list[str]:
    target, kind = action["target"], action["kind"]
    verb = {"merge": ["merge"], "pr-update": ["update"], "pr-comment": ["note", "create"]}[kind]
    # A bare host/group/project resolves on glab's default host when the host is not configured.
    repository = f"https://{target['repository']}"
    words = ["glab", "mr", *verb, str(target["pull_request"]), "--repo", repository]
    if kind == "merge":
        # Without this, glab schedules a merge for later instead of merging the pinned head now.
        return [*words, "--sha", target["head"], "--auto-merge=false", "--yes"]
    if kind == "pr-update":
        title = ["--title", target["title"], "--description-file", target["body_file"]]
        return [*words, *title, "--yes"]
    # glab notes take no body file, so the approved text is the message itself.
    return [*words, "--message", action["text"]]


def _github(action: dict) -> list[str]:
    target, kind = action["target"], action["kind"]
    verb = {"merge": "merge", "pr-update": "edit", "pr-comment": "comment"}[kind]
    words = ["gh", "pr", verb, str(target["pull_request"]), "--repo", target["repository"]]
    if kind == "merge":
        return [*words, "--merge", "--match-head-commit", target["head"]]
    title = ["--title", target["title"]] if kind == "pr-update" else []
    return [*words, *title, "--body-file", target["body_file"]]


def command(action: dict) -> str:
    """The one command a press of this action approves."""
    forge = action["target"].get("forge")
    build = {None: _git, "github": _github, "gitlab": _gitlab}[forge]
    return shlex.join(build(action))


def _text(value: object, kind: str, target: dict) -> str:
    text_name = KINDS[kind][1]
    if not text_name:
        if value:
            raise Refused(f"a {kind} action takes no text")
        return ""
    if kind == "commit":
        return _line(value, text_name.lower(), MAX_BODY)
    # An empty new body keeps an empty description when only the title changes.
    text = field_text(value, text_name.lower(), MAX_BODY, required=kind != "pr-update")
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


def answer(value: int | None, note: str, source: str | None, every: bool = False) -> dict:
    """A press of one action or of all, or a note only. An unverified press is never stored.

    An all press keeps `value` null, so an older board reads it as a note and approves nothing.
    """
    if (value is not None or every) and source not in VERIFIED:
        raise Refused("A button press counts only from the operator's phone or Mac.")
    if value is None and not every and not note:
        raise Refused("Press an action button or write a note, then send again.")
    return {"type": "action", "value": value, "note": note} | ({"all": True} if every else {})


def body_differs(pressed: dict) -> str:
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
            content = stream.read(MAX_BODY + 1)
    except OSError, UnicodeDecodeError:
        return "the body file could not be read"
    if len(content) > MAX_BODY:
        return f"the body file is longer than {MAX_BODY} characters"
    return "" if content == text else "the body file differs from the approved text"


def expect_shape(question: dict, expected: object) -> None:
    """Refuse an expect file of the wrong shape before the take consumes the press."""
    if not question.get("approve_all"):
        if not isinstance(expected, dict):
            raise Refused("the expect file holds one action object")
        return
    count = len(question["actions"])
    if (
        not isinstance(expected, list)
        or len(expected) != count
        or any(entry is not None and not isinstance(entry, dict) for entry in expected)
    ):
        raise Refused(f"the expect file holds a list of {count} action objects or null")


def approve(question: dict, expected: object) -> tuple[list, list[dict], str]:
    """Each pressed position whose action equals its fresh read, the refused ones, and why none.

    The store runs this inside the consuming take, so no caller sees a press without a match.
    The body file lives with the session, so only pickup turns a match into an approval.
    """
    answer = question.get("answer") or {}
    listed = question["actions"]
    every = list(range(1, len(listed) + 1))
    pressed = every if answer.get("all") else [answer["value"]] if answer.get("value") else []
    if expected is None:
        return [], [], "an action answer approves only through pickup --once --expect"
    if answer.get("source") not in VERIFIED:
        return [], [], "the answer has no verified phone or Mac source"
    if not pressed:
        return [], [], "no action button was pressed"
    matched, refused = [], []
    for position in pressed:
        entry = expected[position - 1] if isinstance(expected, list) else expected
        action = listed[position - 1]
        if entry is None:
            refused.append({"action": position, "reason": "the pressed action has no fresh read"})
        # A post without text stores the empty text, so the fresh read gets the same default.
        elif all(
            ({"text": ""} | entry).get(key) == action[key] for key in ("kind", "target", "text")
        ):
            matched.append((position, action))
        else:
            reason = "the pressed action differs from the fresh read"
            refused.append({"action": position, "reason": reason})
    return matched, refused, ""


def taken(question: dict, expected: object) -> dict:
    """An action answer as the take returns it: the matched actions, or none and why."""
    matched, refused, reason = approve(question, expected)
    result = {"type": "action", "note": question["answer"]["note"]}
    if question.get("approve_all"):
        found = [{"action": position} | action for position, action in matched]
        result |= {"matched": found, "refused": refused}
    else:
        # A question without approve_all takes one press and one object, as before.
        reason = reason or (refused[0]["reason"] if refused else "")
        result["matched"] = matched[0][1] if matched else None
    return result | ({"reason": reason} if reason else {})
