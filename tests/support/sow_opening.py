import os
from pathlib import Path
import re

import pytest

from slopmeister import paths
from slopmeister.session import board, hosts
from tests.support.standin import Command, run

SUMMARY = ("Goal", "Plan", "Your call", "Risk", "Proof")
SUMMARY_WORDS = 150
MESSAGE_WORDS = 350
UNREADABLE = {
    "code or a command": r"`",
    "a file path": r"(?:^|\s)[~.]?/\w|\w/[\w.-]+/\w|\b[\w-]+\.[a-z][a-z0-9]+\b",
    "a link": r"https?://",
    "a line reference": r"\blines? \d+\b|[A-Za-z_]:\d+\b",
    "a commit hash": r"\b(?=[0-9a-f]*\d)(?=[0-9a-f]*[a-f])[0-9a-f]{7,40}\b",
    "a step name": r"\bstep \d",
}


def opening_faults(reply):
    """Why a reply is not the plain opening message. An empty list means it is."""
    starts, ends = [], []
    for name in (*SUMMARY, "Details"):
        part = re.search(rf"(?im)^[\s#*>-]*{name}\b", reply)
        if not part or (starts and part.start() < starts[-1]):
            return [f"{name} is missing or out of order"]
        starts.append(part.start())
        ends.append(part.end())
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
    if not asks_the_fork(bodies[2]):
        faults.append("Your call lacks both options or one recommendation")
    return faults


def asks_the_fork(forks):
    local = re.search(r"\blocal(?:ly)?\b|\bthis computer\b", forks, re.I)
    sync = re.search(r"\bsync", forks, re.I)
    decided = (
        r"\bno recommendation\b|\bexcluded?\b|\bout of scope\b|\brejected\b|\bI (?:cho|decid|pick)"
    )
    option = r"(?i:\blocal|\bthis computer\b|\bsync)|\b[AB]\b"
    recommendation = (
        r"(?<!not )(?<!n't )(?<!never )\b(?:recommend(?:s|ation)?|(?:is|are) recommended"
        r"|recommended(?=\s*(?:[.!:*]|\n|$)))\b"
        r"|\(recommended\)"
    )
    picks = [line for line in forks.splitlines() if re.search(recommendation, line, re.I)]
    recommends = any(re.search(option, line) for line in picks)
    affirmed = re.findall(recommendation, forks, re.I)
    recommends = recommends and len(affirmed) == 1
    recommends = recommends and not re.search(decided, forks, re.I)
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


def git(root, cwd, arguments):
    identity = ["-c", "user.name=Smoke", "-c", "user.email=smoke@example.invalid"]
    quiet = ["-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null"]
    argv = ["git", *identity, *quiet, *arguments]
    return run(Command(argv, cwd, environment(), root / ("git-" + arguments[0])))
