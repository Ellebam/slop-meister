"""Read one Antigravity (agy) conversation into a Session. Its transcript holds no working
directory, so the caller gives the workspace that agy's own store binds the conversation to."""

from dataclasses import dataclass, field
import os
from pathlib import Path
import re
import sqlite3

from slopmeister.agy.native import prompt
from slopmeister.session import context_meter
from slopmeister.threads.timing.events import REPORT, Session, Turn, User, epoch
from slopmeister.threads.timing.records import records

EDIT_TOOLS = ("edit_file", "write_file")
# A file read is classified like the shell command that would print the file.
COMMAND_TEXT = {
    "run_command": lambda args: args.get("CommandLine") or "",
    "read_file": lambda args: "cat " + (args.get("Path") or ""),
}
EXIT = re.compile(r"Command exited with code (-?\d+)")
BACKGROUND = re.compile(r"task id: (\S+)")
TASK_END = re.compile(r'Task id "([^"]+)" (finished|was canceled)')
OUTPUT = "Command output:\n"
# A transcript in a shape this reader does not know, which history skips per conversation.
SHAPE_ERRORS = (ValueError, TypeError, KeyError, AttributeError)


@dataclass
class _Reader:
    session: Session
    # A tool result's step index is its call's planner step plus one plus the call's position.
    opened: dict[int, tuple[float, str]] = field(default_factory=dict)
    background: dict[str, tuple[float, str]] = field(default_factory=dict)
    said: list[str] = field(default_factory=list)
    turn_start: float | None = None
    live: bool = False

    def record(self, record: dict) -> None:
        stamp, kind = record.get("created_at"), record.get("type")
        if not isinstance(stamp, str):
            return
        when = epoch(stamp)
        self.session.activity.append(when)
        content = record.get("content")
        text = content if isinstance(content, str) else ""
        if kind in ("USER_INPUT", "SYSTEM_MESSAGE") and self.turn_start is None:
            self.turn_start = when
        handlers = {
            "USER_INPUT": self.user,
            "SYSTEM_MESSAGE": self.returned,
            "PLANNER_RESPONSE": self.planner,
            "GENERIC": self.result,
            "CHECKPOINT": self.checkpoint,
        }
        if handler := handlers.get(kind):
            handler(when, record, text)

    def user(self, when: float, record: dict, text: str) -> None:
        self.session.add_user(when, prompt(text) or text)

    def checkpoint(self, when: float, record: dict, text: str) -> None:
        if text.startswith(context_meter.COMPACTION):
            self.session.compactions += 1

    def planner(self, when: float, record: dict, text: str) -> None:
        self.session.model = record.get("model") or self.session.model
        taken = (record.get("input_tokens") or 0) + (record.get("cache_read_tokens") or 0)
        self.session.tokens.append((when, taken, record.get("output_tokens") or 0))
        self.said.append(text)
        calls = record.get("tool_calls") or []
        step = record.get("step_index")
        for position, call in enumerate(calls):
            if isinstance(call, dict) and isinstance(step, int):
                self.tool(when, step + 1 + position, call)
        # agy retries an errored response inside the same turn.
        if not calls and record.get("status") == "DONE":
            start = self.turn_start if self.turn_start is not None else when
            report = bool(REPORT.search("\n".join(self.said)))
            self.session.turns.append(Turn(when, when - start, report))
            self.said, self.turn_start = [], None

    def tool(self, when: float, step: int, call: dict) -> None:
        name, args = call.get("name"), call.get("args") or {}
        read = COMMAND_TEXT.get(name)
        self.opened[step] = (when, read(args) if read else "")
        if name == "run_command" and self.live:
            self.session.start_command(when, args.get("CommandLine") or "")
        if name in EDIT_TOOLS:
            edits = found if isinstance(found := args.get("Edits"), list) else []
            body = (args.get("Replacement") or "") + (args.get("Content") or "")
            body += "".join(e.get("Replacement") or "" for e in edits if isinstance(e, dict))
            self.session.add_edit(when, args.get("Path") or "", body)

    def result(self, when: float, record: dict, text: str) -> None:
        opened = self.opened.pop(record.get("step_index"), None)
        if not opened:
            return
        status = record.get("status")
        task = BACKGROUND.search(text) if status == "RUNNING" else None
        if task:
            self.background[task.group(1)] = opened
            return
        code = EXIT.search(text)
        failed = status != "DONE" or (code is not None and code.group(1) != "0")
        self.session.add_command((opened[0], when), opened[1], failed)
        output = "" if failed else text.partition(OUTPUT)[2]
        self.session.inbox_result(opened[0], opened[1], output)

    def returned(self, when: float, record: dict, text: str) -> None:
        """A background command ends with its own outcome when agy reports its task end."""
        end = TASK_END.search(text)
        opened = self.background.pop(end.group(1), None) if end else None
        if not end:
            return
        if opened:
            code = EXIT.search(text, end.end())
            failed = end.group(2) != "finished" or code is None or code.group(1) != "0"
            self.session.add_command((opened[0], when), opened[1], failed)
            output = "" if failed else text.partition(OUTPUT)[2]
            self.session.inbox_result(opened[0], opened[1], output)
        self.session.users.append(User(when, "notify"))


def read(
    path: str,
    workspace: str,
    now: float | None = None,
    *,
    strict: bool = False,
    deadline: float | None = None,
) -> Session:
    conversation = Path(path).parents[2].name
    reader = _Reader(Session("agy", conversation, workspace), live=now is not None)
    for record in records(path, strict=strict, deadline=deadline):
        reader.record(record)
    if now is not None:
        for start, text in (*reader.opened.values(), *reader.background.values()):
            reader.session.add_command((start, now), text, False)
    return reader.session


def conversations(home: Path, since: float = 0.0) -> list[tuple[str, str]]:
    """Each transcript changed since then, with the first workspace agy bound its conversation
    to. A later binding is a workspace the conversation only visited. An unreadable or absent
    store gives none, so the other tools' timing stays intact."""
    root = home / context_meter.AGY_STORE
    try:
        bound = context_meter.agy_workspaces(root)
    except sqlite3.Error:
        return []
    found = []
    for conversation, workspaces in bound.items():
        path = str(root / "brain" / conversation / context_meter.FULL_TRANSCRIPT)
        try:
            if workspaces and os.stat(path).st_mtime >= since:
                found.append((path, workspaces[0]))
        except OSError:
            continue
    return found
