"""One worker session as timed events. The classifiers here keep log text out of them."""

from collections.abc import Iterator
from dataclasses import dataclass, field
from datetime import datetime
from itertools import groupby, islice
import json
import re
import shlex

REVIEW = re.compile(r"slopmeister[\"']?\s+review\s+review\b")
# Only where a shell runs it. Notes, commit messages and searches mention the gate far more often.
GATE = re.compile(
    r"(?:^|[;&|({\n])\s*(?:(?:do|then|timeout\s+\S+|\S*time(?:\s+-\w+)*)\s+)*"
    r"(?:task\s+check\b(?!:)|\S*bin/slopmeister[\"']?\s+check\b)([^;&|)\n]*)"
)
# A full gate that ended sooner was refused at once or only looked like a command.
GATE_SECONDS = 30
# What a heredoc holds is written to a file or a program, it is not a command of this shell.
HEREDOC = re.compile(r"<<-?\s*(['\"]?)(\w+)\1[^\n]*\n[\s\S]*?\n\s*\2\b")
# Where a shell starts a command, so a mention in an argument or a commit message is none.
SHELL_START = r"(?:^|[;&|({\n])\s*(?:(?:do|then|timeout\s+\S+)\s+)*"
# The workspace removal that ends a session, where a shell runs it.
REMOVAL = (
    SHELL_START
    + r"(?:\S*slopmeister[\"']?\s+workspace-remove|task\s+(?:--dir\s+\S+\s+)?workspace:remove)\b"
)
CLEANUP = re.compile(REMOVAL + r"(?![^;&|)\n]*--stop-only)")
# An unfinished harvest stops the worker and keeps the workspace.
HARVEST_STOP = re.compile(REMOVAL + r"(?=[^;&|)\n]*--stop-only)")
# Words that start a simple command before its program, and the shells whose script runs it.
COMMAND_PREFIXES = frozenset({"do", "then", "{", "(", "!", "timeout"})
ASSIGNMENT = re.compile(r"[A-Za-z_]\w*=")
SHELLS = frozenset({"bash", "sh", "zsh"})
SCRIPT_OPTION = re.compile(r"-\w*c")
MERGE = ["gh", "pr", "merge"]
HELP = frozenset({"--help", "-h"})
# These options make the gate run a part of its catalogue, or nothing.
GATE_SUBSET = re.compile(r"--(?:layer|ci|kind|list|clean|help)\b")
COMMAND_KINDS = (
    ("tester-launch", re.compile(r"slopmeister\s+tester\s+launch\b")),
    ("tester-collect", re.compile(r"slopmeister\s+tester\s+collect\b")),
    ("ship", re.compile(r"scripts/(?:ship|deliver)\.py\b")),
    ("ci-watch", re.compile(r"\bgh\s+(pr\s+checks|run\s+(watch|view|list))\b")),
    ("pr-merge", re.compile(SHELL_START + r"gh\s+pr\s+merge\b")),
    ("cleanup", CLEANUP),
    ("harvest-stop", HARVEST_STOP),
    ("commit", re.compile(r"\bgit\s+(-C\s+\S+\s+)?commit\b")),
    (
        "test-run",
        re.compile(
            r"\b(pytest|task\s+test\S*|scripts/test-\S+\.sh|npm\s+(run\s+)?test|"
            r"mvn\b[^\n;|&]*\b(test|verify)|gradlew?\b[^\n;|&]*\b(test|check)|"
            r"go\s+test|cargo\s+test|make\s+(test|check))\b"
        ),
    ),
    ("checksum", re.compile(r"\b(shasum|sha256sum|cmp)\b")),
    ("sleep", re.compile(r"^\s*sleep\s+\d+\s*$")),
)
# Time inside these is waiting on another process, not work.
WAIT_KINDS = frozenset(
    {"review-plan", "review-diff", "tester-collect", "tester-run", "ci-watch", "sleep"}
)
TEST_KINDS = frozenset({"test-run", "gate-focused", "gate-full"})
DELIVERED_SKILL = re.compile(r"\.(?:claude|agents)/skills/([a-z][a-z-]*)/SKILL\.md")
REPORT = re.compile(
    r"\*\*Result\*\*[\s\S]*\*\*Your move\*\*|\*\*What changed\*\*[\s\S]*\*\*Next\*\*"
)
EXPLAIN = re.compile(
    r"\?|explain|understand|unclear|confus|what do you mean|plain|dummy|"
    r"versteh|erkl[aä]r|was meinst|warum|wieso",
    re.I,
)
FINALIZE = re.compile(
    r"(?:^|\s)[/$](?:finalize|harvest)\b|^\s*(?:finalize|harvest)\b"
    r"|<command-name>/(?:finalize|harvest)",
    re.I,
)
# A plain order stands alone or leads an explicit testing or merge instruction.
PLAIN_FINALIZE = re.compile(
    r"(?:please,?[ \t]+)?(?:wrap it up|we(?: are|['’]re) done)(?:,?[ \t]+please)?"
    r"(?:[.!]*|(?:[,.!:]\s+|\r?\n\s*)"
    r"(?:testing accepted|(?:please[ \t]+)?merge(?: it| the pull request)?)[.!]*)",
    re.I,
)
RELAY = re.compile(r"^\s*Dispatcher here", re.I)
INBOX_NOTICE = re.compile(r"^You have \d+ orchestration messages?\. Run `orca orchestration check")
INBOX_RUN = re.compile(r" --run (run_[a-zA-Z0-9_-]+)\b")
ANSWER_RELAY = re.compile(
    r"^\[(?:board answer \d+ relayed by manager [\w-]+|"
    r"relayed by manager [\w-]+ on the operator's order)\]"
)
RESOURCE_RELEASE = re.compile(
    r"(?:shared )?(?:lab|slot|device)(?: (?:is|has been))? (?:released|available|free)[.!]?",
    re.I,
)
KICKOFF_MODE = re.compile(r"^Mode:\s*(spine|freeform)\s*$", re.M)
# Kickoffs name the manager in prose, so only the first sentence of a `- Manager` line counts.
MANAGER = re.compile(
    r"^- Manager(?:(?:[ ,]+[A-Za-z][A-Za-z' ,]*)?:| is) ([^\n]*?)(?:\.(?:\s|$)|$)", re.M
)
MANAGER_ADDRESS = re.compile(
    r"\brun:(run_[A-Za-z0-9_-]{1,128})"
    r"|\b(bot:[A-Za-z0-9][A-Za-z0-9_-]{0,63})"
    r"(?=$|[.,;:)\]`'\"]|\s+(?:\(|host\b|on\b|is\b|the\b|and\b|or\b|for\b|with\b))"
)
# A bare host after a comma is a capitalized name, so a following role description is not one.
MANAGER_HOST = re.compile(
    r"\bhost ([A-Za-z][\w-]*)|\(([A-Za-z][\w-]*)\)|, (?!host )([A-Z][\w-]*)(?:[, ]|$)"
)
# A managed worker mails its testing handoff to the manager instead of writing it in chat.
HANDOFF_SUBJECT = re.compile(r"\b(?:ready|handoff|done|ci\s+green)\b", re.I)
NOT_HANDOFF = re.compile(r"\bnot\b", re.I)
VALIDATION = "## Validation"
TEST_GUIDE = re.compile(r"TEST-GUIDE[^/]*\.md$")
NOT_SOURCE = re.compile(r"-NOTES\.md$|/memory/|/tmp/|/scratchpad/|/\.slopmeister/vault/|/My Drive/")


def epoch(stamp: str) -> float:
    return datetime.fromisoformat(stamp.replace("Z", "+00:00")).timestamp()


def _simple_commands(text: str, posix: bool = False) -> Iterator[Iterator[str]]:
    """The words of each simple command. Raises ValueError on an unclosed quote."""
    # A quoted semicolon stays an argument. Only POSIX words join quotes such as '"'"'.
    lexer = shlex.shlex(text[:8192], posix=posix, punctuation_chars=";&|\n")
    lexer.whitespace = " \t\r"
    lexer.whitespace_split = True
    for separator, group in groupby(lexer, lambda word: bool(re.fullmatch(r"[;&|\n]+", word))):
        if not separator:
            yield group


def _review_mode(text: str) -> str:
    try:
        for words in _simple_commands(text):
            if mode := _review_arguments(words):
                return mode
    except ValueError:
        return ""
    return ""


def _merges(text: str, depth: int = 0) -> bool:
    """A merge the shell runs, also in a `bash -c` script, not merge text in an argument or help."""
    try:
        return any(_merge_words(list(words), depth) for words in _simple_commands(text, posix=True))
    except ValueError:
        return False


def _merge_words(words: list[str], depth: int) -> bool:
    while words and (words[0] in COMMAND_PREFIXES or ASSIGNMENT.match(words[0])):
        words = words[2:] if words[0] == "timeout" else words[1:]
    if words[:1] and words[0].rsplit("/", 1)[-1] in SHELLS and len(words) > 2:
        script = SCRIPT_OPTION.fullmatch(words[1])
        return bool(script) and depth < 2 and _merges(words[2], depth + 1)
    return [word.lstrip("({") for word in words[:3]] == MERGE and not HELP & set(words[3:])


def _review_arguments(arguments: Iterator[str]) -> str:
    program = next(arguments).strip("\"'").rsplit("/", 1)[-1]
    if program != "slopmeister" or list(islice(arguments, 2)) != ["review", "review"]:
        return ""
    for argument in arguments:
        if argument == "--mode":
            mode = next(arguments, "").strip("\"'")
            return mode if mode in ("plan", "diff") else ""
        if argument in ("--mode=plan", "--mode=diff"):
            return argument[7:]
        if argument in ("--prompt", "--cwd", "--direction", "--read-dir", "--guide"):
            next(arguments, None)
    return ""


def manager(sentence: str) -> tuple[str | None, str] | None:
    """Host and Run or bot address of one manager sentence, the host only where it is named."""
    address = MANAGER_ADDRESS.search(sentence)
    if not address:
        return None
    host = MANAGER_HOST.search(sentence[: address.start()] + sentence[address.end() :])
    return (next(filter(None, host.groups())) if host else None), address[1] or address[2]


def _subject(arguments: Iterator[str]) -> str:
    for argument in arguments:
        if argument == "--subject":
            return next(arguments, "")
        if argument.startswith("--"):
            next(arguments, None)
    return ""


def _handoff(text: str) -> bool:
    """Only the subject argument of a real Orca send counts, never its body or a printed copy."""
    try:
        words = shlex.split(text[:8192])
    except ValueError:
        return False
    send = ["orchestration", "send"]
    for index, word in enumerate(words):
        if word.rsplit("/", 1)[-1] in ("orca", "orca-ide") and words[index + 1 : index + 3] == send:
            subject = _subject(iter(words[index + 3 :]))
            return bool(HANDOFF_SUBJECT.search(subject)) and not NOT_HANDOFF.search(subject)
    return False


def command_kind(text: str) -> str:
    text = HEREDOC.sub("", text)
    if "orchestration" in text and _handoff(text):
        return "handoff"
    if REVIEW.search(text) and (mode := _review_mode(text)):
        return "review-" + mode
    gate = GATE.search(text)
    if gate:
        return "gate-focused" if GATE_SUBSET.search(gate.group(1)) else "gate-full"
    return next(
        (
            kind
            for kind, pattern in COMMAND_KINDS
            if pattern.search(text) and (kind != "pr-merge" or _merges(text))
        ),
        "other",
    )


def user_kind(text: str, first: bool) -> str:
    if text.startswith("[Request interrupted"):
        return "interrupt"
    if RELAY.search(text):
        return "relay"
    if FINALIZE.search(text) or PLAIN_FINALIZE.fullmatch(text.strip()):
        return "finalize"
    ordinary = "kickoff" if first else "operator"
    return "notice" if INBOX_NOTICE.match(text) else ordinary


def _checks_run(command: str, run: str) -> bool:
    try:
        args = shlex.split(command)
    except ValueError:
        return False
    executables = ("orca", "orca-ide", "$orca_cli", "${orca_cli}")
    if not args or args[0].rsplit("/", 1)[-1] not in executables:
        return False
    if args[1:3] != ["orchestration", "check"] or args.count("--run") != 1:
        return False
    index = args.index("--run") + 1
    options = [arg for arg in args[3:] if arg.startswith("-")]
    return (
        args[index : index + 1] == [run]
        and "--json" in options
        and set(options) <= {"--run", "--terminal", "--json", "--wait", "--timeout-ms", "--full"}
        and all(
            re.fullmatch(r"[\w-]+", arg)
            or arg in ("$ORCA_TERMINAL_HANDLE", "${ORCA_TERMINAL_HANDLE}")
            for arg in args[3:]
        )
    )


def _inbox_source(output: object) -> str:
    if not isinstance(output, str) or len(output) > 131072:
        return ""
    try:
        envelope = json.loads(output)
    except ValueError, RecursionError:
        return ""
    source = ""
    match envelope:
        case {"ok": True, "result": {"messages": [dict() as message]} as result} if not result.get(
            "truncated"
        ):
            body = message.get("body")
            if isinstance(body, str) and ANSWER_RELAY.match(body):
                source = "relayed"
            elif isinstance(body, str) and RESOURCE_RELEASE.fullmatch(body.strip()):
                source = "event"
    return source


@dataclass
class Command:
    start: float
    end: float
    kind: str
    failed: bool


@dataclass
class Turn:
    end: float
    seconds: float
    report: bool


@dataclass
class User:
    when: float
    kind: str
    explains: bool = False
    source: str = ""


@dataclass
class Session:
    """What one session did and when, with no text from its log."""

    tool: str
    session_id: str = ""
    cwd: str = ""
    model: str = ""
    effort: str = ""
    mode: str = "unknown"
    plot: str | None = None
    resumed: bool = False
    manager: tuple[str | None, str] | None = None
    users: list[User] = field(default_factory=list)
    turns: list[Turn] = field(default_factory=list)
    commands: list[Command] = field(default_factory=list)
    command_starts: list[tuple[float, str]] = field(default_factory=list)
    skills: list[tuple[float, str]] = field(default_factory=list)
    edits: list[tuple[float, str]] = field(default_factory=list)
    tokens: list[tuple[float, int, int]] = field(default_factory=list)
    approvals: list[tuple[float, float]] = field(default_factory=list)
    tester_runs: list[str] = field(default_factory=list)
    activity: list[float] = field(default_factory=list)
    sources: set[str] = field(default_factory=set)
    compactions: int = 0
    cost_usd: float = 0.0
    lines: int = 0
    notice_run: str = ""

    def add_user(self, when: float, text: str) -> None:
        first = not any(user.kind in ("kickoff", "operator") for user in self.users)
        kind = user_kind(text, first)
        if kind == "kickoff":
            mode = KICKOFF_MODE.search(text)
            self.mode = mode.group(1) if mode else "unknown"
            self.resumed = "## Resume" in text
            owners = set(filter(None, map(manager, MANAGER.findall(text))))
            self.manager = next(iter(owners)) if len(owners) == 1 else None
        explains = kind == "operator" and bool(EXPLAIN.search(text))
        source = "relayed" if ANSWER_RELAY.match(text) else ""
        if source and kind != "finalize":
            kind = "operator"
        self.users.append(User(when, kind, explains, source))
        run = INBOX_RUN.search(text) if kind == "notice" else None
        self.notice_run = run.group(1) if run else ""

    def inbox_result(self, start: float, command: str, output: object) -> None:
        """Attribute only the matching inbox check in the turn opened by this notice."""
        if not self.notice_run or len(command) > 4096 or "orchestration check" not in command:
            return
        user = self.users[-1]
        if (
            user.kind != "notice"
            or user.when > start
            or (self.turns and self.turns[-1].end > user.when)
        ):
            return
        if not _checks_run(command, self.notice_run):
            return
        self.notice_run = ""
        source = _inbox_source(output)
        if source:
            user.source = source
            if source == "relayed":
                user.kind = "operator"

    def add_command(self, span: tuple[float, float], text: str, failed: bool) -> None:
        kind = command_kind(text)
        if kind in ("handoff", "pr-merge", "cleanup", "harvest-stop") and failed:
            kind = "other"
        if kind == "gate-full" and span[1] - span[0] < GATE_SECONDS:
            kind = "gate-focused"
        self.commands.append(Command(span[0], span[1], kind, failed))
        self.skills.extend((span[0], name) for name in DELIVERED_SKILL.findall(text))

    def start_command(self, when: float, text: str) -> None:
        kind = command_kind(text)
        if kind in ("review-plan", "review-diff", "ship", "tester-launch"):
            self.command_starts.append((when, kind))

    def add_edit(self, when: float, path: str, body: str) -> None:
        if TEST_GUIDE.search(path):
            kind = "guide"
        elif VALIDATION in body:
            kind = "validation"
        elif NOT_SOURCE.search(path):
            return
        else:
            kind = "source"
            self.sources.add(path)
        self.edits.append((when, kind))
