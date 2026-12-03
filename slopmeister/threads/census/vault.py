"""Vault calls and the weekly vault counts. Only kinds, sizes and field IDs leave this module.

A vault call is one tool call whose input names the vault, or that runs with the working
directory inside it. One call is one result, also a command that prints several notes.
"""

from collections import defaultdict
from collections.abc import Iterator
import json
from pathlib import Path
import re

from slopmeister.threads.census.records import (
    Interval,
    Session,
    VaultCall,
    label,
    mapping,
    stamp,
)

VAULT_MARKS = (".slopmeister/vault", "SLOPMEISTER_VAULT")
CLAUDE_TOOLS = frozenset({"Read", "Grep", "Glob", "Bash"})
SEARCH_TOOLS = frozenset({"Grep", "Glob"})
SEARCH_PROGRAMS = frozenset({"rg", "grep", "find", "ls", "fd", "tree"})
# Commands that move the shell, label output or trim a listing, and never open a note.
NEUTRAL_PROGRAMS = frozenset(
    {"cd", "echo", "export", "printf", "head", "tail", "sort", "uniq", "wc", "cut", "true"}
)
# Shell words, quoted strings whole, so a `|` inside a quoted search pattern splits nothing.
SHELL_TOKENS = re.compile(r"""'[^']*'|"(?:[^"\\]|\\.)*"|&&|\|\|?|;|\n|[^'"&|;\n]+|.""", re.S)
SEPARATORS = frozenset({"&&", "||", "|", ";", "\n"})
# A path may end at the field folder, as a `cd` target or a Codex `workdir` does.
FIELD = re.compile(r"(?<![A-Za-z0-9_])(?:fields|_archived)/([a-z0-9][a-z0-9-]*)(?=[/\"'\s;&|)]|$)")
# A result line that starts with a field path, as search and list output print it. A path
# inside note text is a pointer, but a compound read can carry a listing, so every result counts
# and the safety count leans high.
LISTED = re.compile(r"^[ \t]*(?:\S*/)?(?:fields|_archived)/([a-z0-9][a-z0-9-]*)/", re.M)
MAIN_ROLES = frozenset({"dispatcher", "direct", "worker", "launched"})
# The research measured the share of read results above this size.
LARGE_READ = 8000
# A double-quoted literal in a Codex script or JSON argument.
LITERAL = re.compile(r'"((?:[^"\\]|\\.)*)"')
CODEX_CALLS = frozenset({"custom_tool_call", "function_call"})
CODEX_RESULTS = frozenset({"custom_tool_call_output", "function_call_output"})
CODEX_EDIT = "apply_patch"
# Only these tables of fields/_INDEX.md hold client fields.
CLIENT_TABLES = ("engagements", "paperwork", "archived")
FIELD_ID = re.compile(r"[a-z0-9][a-z0-9-]*")


def named(text: str) -> bool:
    return any(mark in text for mark in VAULT_MARKS)


def _commands(command: str) -> list[str]:
    parts, current = [], ""
    for token in SHELL_TOKENS.findall(command):
        if token in SEPARATORS:
            parts.append(current)
            current = ""
        else:
            current += token
    return [*parts, current]


def kind(command: str) -> str:
    """Search when every command starts with a search program, ignoring neutral ones."""
    programs = []
    for part in _commands(command):
        words = [word for word in part.split() if "=" not in word.split("/")[0]]
        if words:
            programs.append(words[0].rsplit("/", 1)[-1])
    used = [program for program in programs if program not in NEUTRAL_PROGRAMS]
    return "search" if used and all(p in SEARCH_PROGRAMS for p in used) else "read"


def fields(text: str) -> frozenset[str]:
    return frozenset(FIELD.findall(text))


def unpacked(text: str) -> str:
    """The text with its JSON string literals decoded, because Codex packs command output
    into JSON with escaped line ends."""
    found = [literal for literal in LITERAL.findall(text) if "\\n" in literal]
    return "\n".join([text, *map(_decoded, found)])


def text_of(value: object) -> str:
    if isinstance(value, str):
        return value
    items = value if isinstance(value, list) else []
    return "".join(str(mapping(item).get("text", "")) for item in items)


class Calls:
    """Pending calls of one log, matched to their results by tool call ID."""

    def __init__(self, session: Session) -> None:
        self.session = session
        self.pending: dict[str, tuple[int, str]] = {}
        self.seen: set[str] = set()

    def use(self, call_id: str | None, call: VaultCall, target: str) -> None:
        if call_id in self.seen:
            return
        if call_id is not None:
            self.seen.add(call_id)
            self.pending[call_id] = (len(self.session.vault), target)
        self.session.vault.append(call)

    def result(self, call_id: str | None, value: object, error: bool = False) -> None:
        found = self.pending.pop(call_id, None) if call_id is not None else None
        if found is None:
            return
        index, target = found
        call, text = self.session.vault[index], text_of(value)
        self.session.vault[index] = VaultCall(
            call.timestamp,
            call.kind,
            len(text.encode()),
            fields(target) | frozenset(LISTED.findall(unpacked(text))),
            error,
        )


def claude_records(path: Path, session: Session, rows: Iterator[dict]) -> Iterator[dict]:
    """Pass a Claude log's records through and keep its vault calls on the way."""
    # A helper log sits in <session>/subagents/, so its parent session owns its vault reads.
    session.key = path.parent.parent.name if session.role == "subagent" else path.stem
    calls = Calls(session)
    for record in rows:
        if session.role == "subagent" or not record.get("isSidechain"):
            claude(record, calls)
        yield record


def claude(record: dict, calls: Calls) -> None:
    content = mapping(record.get("message")).get("content")
    for part in map(mapping, content if isinstance(content, list) else []):
        if part.get("type") == "tool_use" and record.get("type") == "assistant":
            name = label(part.get("name"))
            arguments = mapping(part.get("input"))
            target = json.dumps(arguments)
            inside = named(label(record.get("cwd")) or "")
            if name not in CLAUDE_TOOLS or not (named(target) or inside):
                continue
            command = str(arguments.get("command", ""))
            found = "search" if name in SEARCH_TOOLS else "read"
            found = kind(command) if name == "Bash" else found
            calls.use(
                label(part.get("id")), VaultCall(stamp(record.get("timestamp")), found), target
            )
        elif part.get("type") == "tool_result":
            calls.result(
                label(part.get("tool_use_id")), part.get("content"), part.get("is_error") is True
            )


def _decoded(literal: str) -> str:
    try:
        return str(json.loads(f'"{literal}"'))
    except ValueError:
        return literal


def codex(record: dict, calls: Calls) -> None:
    payload = mapping(record.get("payload"))
    if payload.get("type") in CODEX_RESULTS:
        calls.result(label(payload.get("call_id")), payload.get("output"))
        return
    if payload.get("type") not in CODEX_CALLS or payload.get("name") == CODEX_EDIT:
        return
    text = str(payload.get("input") or payload.get("arguments") or "")
    if not (named(text) or named(calls.session.cwd or "")):
        return
    commands = [_decoded(s) for s in LITERAL.findall(text) if " " in s]
    commands = [s for s in commands if named(s)] or commands or [text]
    found = "search" if all(kind(command) == "search" for command in commands) else "read"
    calls.use(label(payload.get("call_id")), VaultCall(stamp(record.get("timestamp")), found), text)


def client_rows(root: Path) -> list[tuple[str, str]] | None:
    """The name and ID cells of the client tables in the vault index, or None when unreadable."""
    try:
        text = (root / "fields/_INDEX.md").read_text()
    except OSError, UnicodeDecodeError:
        return None
    found, table = [], False
    for line in text.splitlines():
        if line.startswith("## "):
            table = line[3:].strip().lower().startswith(CLIENT_TABLES)
            continue
        cells = [cell.strip() for cell in line.strip().strip("|").split("|")]
        if table and line.startswith("|") and len(cells) > 1 and FIELD_ID.fullmatch(cells[1]):
            found.append((cells[0], cells[1]))
    return found or None


def client_fields(root: Path) -> frozenset[str] | None:
    rows = client_rows(root)
    return None if rows is None else frozenset(field for _, field in rows)


def _week_sessions(sessions: list[Session], interval: Interval, roles: frozenset[str]):
    for session in sessions:
        if session.role not in roles:
            continue
        weeks: dict[str, list[VaultCall]] = defaultdict(list)
        for call in session.vault:
            if interval.contains(call.timestamp):
                weeks[interval.week(call.timestamp)].append(call)
        for week, selected in weeks.items():
            yield session, week, selected


def _bytes(sizes: list[int]) -> dict:
    ordered = sorted(sizes)
    return {
        "sessions": len(ordered),
        "p50": ordered[len(ordered) // 2],
        "p90": ordered[min(len(ordered) - 1, int(len(ordered) * 0.9))],
        "total": sum(ordered),
    }


def _reads(calls: list[VaultCall]) -> dict:
    reads = [call for call in calls if call.kind == "read"]
    sized = [call for call in reads if call.size is not None]
    large = sum(call.size > LARGE_READ for call in sized if call.size is not None)
    return {
        "reads": len(sized),
        "large": large,
        "share": round(large / len(sized), 4) if sized else None,
        "no_result": len(reads) - len(sized),
    }


def _exposure(sessions, interval, plot_of, clients) -> dict:
    """Client plot sessions that received another client's field, a helper under its parent."""
    found: dict = defaultdict(lambda: defaultdict(set))
    seen: dict = defaultdict(set)
    for session, week, selected in _week_sessions(sessions, interval, MAIN_ROLES | {"subagent"}):
        plot = plot_of(session)
        if plot not in clients:
            continue
        key = (session.client, session.key or str(id(session)))
        seen[(week, session.client)].add(key)
        for call in selected:
            if call.size is not None and not call.error:
                found[(week, session.client, plot)][key] |= (call.fields & clients) - {plot}
    result: dict = defaultdict(dict)
    for (week, client, plot), keys in sorted(found.items()):
        pairs = sum(len(names) for names in keys.values())
        if pairs:
            result[(week, client)][plot] = {
                "sessions": sum(bool(names) for names in keys.values()),
                "pairs": pairs,
            }
    return {key: {"client_sessions": len(seen[key]), "plots": result.get(key, {})} for key in seen}


def summarize(sessions: list[Session], interval: Interval, plot_of, clients) -> dict:
    sizes: dict = defaultdict(lambda: defaultdict(lambda: defaultdict(list)))
    incomplete: dict = defaultdict(lambda: defaultdict(lambda: defaultdict(int)))
    reads: dict = defaultdict(lambda: defaultdict(lambda: defaultdict(list)))
    for session, week, selected in _week_sessions(sessions, interval, MAIN_ROLES):
        plot = plot_of(session)
        reads[week][session.client][plot].extend(selected)
        if any(call.size is None for call in selected):
            incomplete[week][session.client][plot] += 1
        else:
            sizes[week][session.client][plot].append(sum(call.size or 0 for call in selected))
    exposure = _exposure(sessions, interval, plot_of, clients) if clients is not None else None
    # A helper's foreign read counts even when its parent made no vault call that week.
    weeks = sorted(set(sizes) | set(incomplete) | set(reads) | {week for week, _ in exposure or {}})
    return {
        "large_read_bytes": LARGE_READ,
        "client_fields": len(clients) if clients is not None else None,
        "weeks": {week: _week(week, sizes, incomplete, reads, exposure) for week in weeks},
    }


def _week(week, sizes, incomplete, reads, exposure) -> dict:
    result = {}
    for client in ("claude", "codex"):
        plots = reads[week][client]
        result[client] = {
            "bytes": {plot: _bytes(values) for plot, values in sorted(sizes[week][client].items())},
            "incomplete": dict(sorted(incomplete[week][client].items())),
            "reads": {
                "all": _reads([call for calls in plots.values() for call in calls]),
                "plots": {plot: _reads(calls) for plot, calls in sorted(plots.items())},
            },
            "exposure": (
                None
                if exposure is None
                else exposure.get((week, client), {"client_sessions": 0, "plots": {}})
            ),
        }
    return result
