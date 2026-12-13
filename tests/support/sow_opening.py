import json
import os
from pathlib import Path
import re

import pytest

from slopmeister import paths
from slopmeister.session import board, hosts
from tests.support.standin import Command, put, require, run

SUMMARY = ("Goal", "Plan", "New", "Your call", "Risk", "Proof")
SUMMARY_WORDS = 200
MESSAGE_WORDS = 350
ROUTE_START = re.compile(r"^\s*(?:[-*]\s*)?(?:\*\*)?proof route:", re.I)
NAMED_CHOICES = (
    ("local", r"(?i:\blocal|\bthis computer\b)"),
    ("sync", r"(?i:\bsync)"),
)
LETTER_CHOICES = (
    ("local", r"\bA\b"),
    ("sync", r"\bB\b"),
)
UNREADABLE = {
    "code or a command": r"`",
    "a file path": r"(?:^|\s)[~.]?/\w|\w/[\w.-]+/\w|\b[\w-]+\.[a-z][a-z0-9]+\b",
    "a link": r"https?://",
    "a line reference": r"\blines? \d+\b|[A-Za-z_]:\d+\b",
    "a commit hash": r"\b(?=[0-9a-f]*\d)(?=[0-9a-f]*[a-f])[0-9a-f]{7,40}\b",
    "a step name": r"\bstep \d",
}


def _header(name):
    return re.compile(rf"(?im)^(?:#{{1,6}}[ \t]*{name}\b|\*\*{name}:?\*\*|{name}:|{name}[ \t]*$)")


def proof_routes(section):
    """Proof-route lines in ## Plan, pairing a standalone line with one preceding nonblank line."""
    lines = section.splitlines()
    return [
        f"{lines[i - 1]}\n{line}"
        if i > 0 and lines[i - 1].strip() and ROUTE_START.match(line)
        else line
        for i, line in enumerate(lines)
        if re.search(r"proof route:", line, re.I)
    ]


def opening_faults(reply):
    """Why a reply is not the plain opening message. An empty list means it is."""
    starts, ends = [], []
    pos = 0
    for name in (*SUMMARY, "Details"):
        part = _header(name).search(reply, pos)
        if not part:
            return [f"{name} is missing or out of order"]
        starts.append(part.start())
        ends.append(part.end())
        pos = part.end()
    bodies = [reply[end:start] for end, start in zip(ends, [*starts[1:], len(reply)], strict=True)]
    summary = reply[: starts[-1]]
    faults = [
        f"the summary contains {what}"
        for what, sign in UNREADABLE.items()
        if re.search(sign, summary, re.M | re.I)
    ]
    if reply[: starts[0]].strip():
        faults.append("text stands before Goal")
    if not all(re.search(r"\w", body) for body in bodies):
        faults.append("a part is empty")
    if len(summary.split()) > SUMMARY_WORDS:
        faults.append(f"the summary exceeds {SUMMARY_WORDS} words")
    if len(reply.split()) > MESSAGE_WORDS:
        faults.append(f"the message exceeds {MESSAGE_WORDS} words")
    if not asks_the_fork(bodies[SUMMARY.index("Your call")]):
        faults.append("Your call lacks both options or one recommendation")
    return faults


def _matched_choices(text, *, letters=True):
    named = {name for name, pat in NAMED_CHOICES if re.search(pat, text)}
    if named or not letters:
        return named
    return {name for name, pat in LETTER_CHOICES if re.search(pat, text)}


def _clause_before(text):
    clause = re.split(r"\bor\b|[,;]", text, flags=re.I)[-1]
    if _matched_choices(clause, letters=False):
        return clause
    branch = re.split(r"\bor\b", text, flags=re.I)[-1]
    if _matched_choices(branch, letters=False):
        return branch
    return clause if _matched_choices(clause) else branch


def _recommended_scope(line, sentence, match):
    if match.group(0).lower() == "(recommended)":
        return _clause_before(sentence[: match.start()])
    if re.fullmatch(r"\W*(?:recommended|I\s+recommend\s+this)\W*", sentence, re.I):
        return line
    after = sentence[match.start() :]
    if _matched_choices(after):
        return after
    return _clause_before(sentence[: match.start()].rstrip(" ,:*"))


def asks_the_fork(forks):
    forks = re.sub(r"\(recommended\s+for\s+[^()\s][^()\n]*\)", "(recommended)", forks, flags=re.I)
    local = re.search(r"\blocal(?:ly)?\b|\bthis computer\b", forks, re.I)
    sync = re.search(r"\bsync", forks, re.I)
    decided = (
        r"\bno recommendation\b|\bexcluded?\b|\bout of scope\b|\brejected\b|\bI (?:cho|decid|pick)"
    )
    recommendation = (
        r"(?<!not )(?<!n't )(?<!never )\b(?:recommend(?:s|ation)?|(?:is|are) recommended"
        r"|recommended(?=\s*(?:[.!:*]|\n|$)))\b"
        r"|\(recommended\)"
    )
    picked = {
        name
        for line in forks.splitlines()
        for sentence in re.split(r"(?<=[.!?])\s+", line)
        for match in re.finditer(recommendation, sentence, re.I)
        for name in _matched_choices(_recommended_scope(line, sentence, match))
    }
    recommends = len(picked) == 1 and not re.search(decided, forks, re.I)
    return bool(local and sync and recommends)


def environment():
    # The smoke keeps the real home, so a question its session asks must not reach a real board.
    if hosts.host(Path.home(), board.PART) is not None:
        pytest.exit(f"live smoke stopped: ~/{hosts.HOSTS} names a decision board machine", 1)
    drop = ("GIT_CONFIG", "CLAUDE_CONFIG_DIR", "ORCA_")
    # A nested client must not reuse its parent's active tool-call identity.
    return {
        key: value
        for key, value in os.environ.items()
        if key != "CODEX_TOOL_CALL_ID" and not key.startswith(drop)
    }


def claude_environment(cwd, env=None):
    """`env`, environment() by default, plus the Claude account a start in `cwd` uses now."""
    account = paths.claude_env(Path(cwd))
    env = dict(environment() if env is None else env)
    env.update({key: account[key] for key in paths.CLAUDE_ACCOUNT_KEYS if key in account})
    return env


def cut_off_board(root, snapshot):
    """Point a delivered board client at a socket that does not exist, so no hook has to load."""
    config, client = root / "board/board.json", snapshot / "slopmeister/session/board.py"
    put(config, json.dumps({"agent_socket": str(root / "board/no-board.sock")}))
    config.chmod(0o600)
    real, text = 'Path("/etc/slopmeister/decision-board.json")', client.read_text()
    require(text.count(real) == 1, f"{client} no longer names {real}, so it can reach a real board")
    client.chmod(0o600)
    client.write_text(text.replace(real, f"Path({str(config)!r})"))


def git(root, cwd, arguments):
    identity = ["-c", "user.name=Smoke", "-c", "user.email=smoke@example.invalid"]
    quiet = ["-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null"]
    argv = ["git", *identity, *quiet, *arguments]
    return run(Command(argv, cwd, environment(), root / ("git-" + arguments[0])))
