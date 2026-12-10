"""Fixed command builders and field-shape validators for decision board actions."""

import os
from pathlib import Path
import re
import shlex

MAX_PATH = 1024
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


class Refused(ValueError):
    """A request the board declines, with a message safe to show the caller."""


def field_text(value: object, spec: tuple[str, int], *, required: bool = True) -> str:
    """Stripped text within its limit, the board's one check for every text field."""
    name, limit = spec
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
    invalid = (
        not isinstance(value, str)
        or not BRANCH.fullmatch(value)
        or ".." in value
        or "//" in value
        or value.endswith((".lock", "/", "."))
    )
    if invalid:
        raise Refused("a branch must be a plain branch name")
    return value


def _path(value: object) -> str:
    invalid = (
        not isinstance(value, str)
        or not value.startswith("/")
        or len(value) > MAX_PATH
        or os.path.normpath(value) != value
        or any(ord(character) < 32 for character in value)
        or not value.isprintable()
    )
    if invalid:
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


def line_text(value: object, spec: tuple[str, int]) -> str:
    """One line kept exactly, because pickup compares the unchanged text with it."""
    line = field_text(value, spec)
    if line.splitlines() != [line] or line != value:
        raise Refused(f"{spec[0]} is one line without surrounding space")
    return line


def _title(value: object) -> str:
    return line_text(value, ("a pull request title", 256))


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
    legacy = Path(directory, LEGACY_SHIP).is_file() and not Path(directory, SHIP).is_file()
    helper = LEGACY_SHIP if legacy else SHIP
    return ["python3", f"{directory}/{helper}", "--push-only", "--cwd", directory]


def _gitlab(action: dict) -> list[str]:
    target, kind = action["target"], action["kind"]
    verb = {"merge": ["merge"], "pr-update": ["update"], "pr-comment": ["note", "create"]}[kind]
    repository = f"https://{target['repository']}"
    words = ["glab", "mr", *verb, str(target["pull_request"]), "--repo", repository]
    if kind == "merge":
        return [*words, "--sha", target["head"], "--auto-merge=false", "--yes"]
    if kind == "pr-update":
        title = ["--title", target["title"], "--description-file", target["body_file"]]
        return [*words, *title, "--yes"]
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
