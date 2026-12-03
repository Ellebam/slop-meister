"""Read one Claude Code session log into a Session."""

from dataclasses import dataclass, field
import os
import re

from slopmeister.threads.timing.events import REPORT, Session, Turn, User, epoch
from slopmeister.threads.timing.records import records

TASK_ID = re.compile(r"<task-id>([^<]+)</task-id>")
EDIT_TOOLS = ("Edit", "Write", "NotebookEdit")
INPUT_KEYS = ("input_tokens", "cache_read_input_tokens", "cache_creation_input_tokens")
# A file read is classified like the shell command that would print the file.
COMMAND_TEXT = {
    "Bash": lambda data: data.get("command") or "",
    "Read": lambda data: "cat " + (data.get("file_path") or ""),
}


@dataclass
class _Reader:
    session: Session
    opened: dict[str, tuple[float, str]] = field(default_factory=dict)
    background: dict[str, tuple[float, str]] = field(default_factory=dict)
    counted: set[str] = field(default_factory=set)
    said: list[str] = field(default_factory=list)
    live: bool = False

    def record(self, record: dict) -> None:
        kind, stamp = record.get("type"), record.get("timestamp")
        if kind == "cost-state":
            self.session.cost_usd = record.get("totalCostUSD") or 0.0
            added, removed = record.get("totalLinesAdded"), record.get("totalLinesRemoved")
            self.session.lines = (added or 0) + (removed or 0)
        if not stamp or kind == "attachment" or record.get("isSidechain"):
            return
        when = epoch(stamp)
        self.session.cwd = self.session.cwd or record.get("cwd") or ""
        self.session.activity.append(when)
        handler = {"system": self.system, "assistant": self.assistant, "user": self.user}.get(kind)
        if handler:
            handler(when, record)

    def system(self, when: float, record: dict) -> None:
        subtype = record.get("subtype")
        if subtype == "turn_duration":
            seconds = (record.get("durationMs") or 0) / 1000
            report = bool(REPORT.search("\n".join(self.said)))
            self.session.turns.append(Turn(when, seconds, report))
            self.said = []
        elif subtype == "compact_boundary":
            self.session.compactions += 1

    def assistant(self, when: float, record: dict) -> None:
        message = record.get("message") or {}
        model = message.get("model")
        if model and model != "<synthetic>":
            self.session.model = model
        self.session.effort = record.get("effort") or self.session.effort
        self.usage(when, message)
        content = message.get("content")
        for block in content if isinstance(content, list) else []:
            if block.get("type") == "text":
                self.said.append(block.get("text") or "")
            elif block.get("type") == "tool_use":
                self.tool(when, block)

    def usage(self, when: float, message: dict) -> None:
        if message.get("id") in self.counted:
            return
        self.counted.add(message.get("id"))
        usage = message.get("usage") or {}
        taken = sum(usage.get(key) or 0 for key in INPUT_KEYS)
        self.session.tokens.append((when, taken, usage.get("output_tokens") or 0))

    def tool(self, when: float, block: dict) -> None:
        name, data = block.get("name"), block.get("input") or {}
        read = COMMAND_TEXT.get(name)
        self.opened[block.get("id")] = (when, read(data) if read else "")
        if name == "Skill":
            self.session.skills.append((when, (data.get("skill") or "").split(":")[-1]))
        if name == "Bash" and self.live:
            self.session.start_command(when, data.get("command") or "")
        if name in EDIT_TOOLS:
            body = (data.get("new_string") or "") + (data.get("content") or "")
            self.session.add_edit(when, data.get("file_path") or "", body)

    def user(self, when: float, record: dict) -> None:
        content = (record.get("message") or {}).get("content")
        if record.get("isMeta"):
            return
        if isinstance(content, list) and any(b.get("type") == "tool_result" for b in content):
            self.results(when, record)
            return
        text = content if isinstance(content, str) else _text(content or [])
        origin = (record.get("origin") or {}).get("kind")
        if origin == "task-notification" or text.startswith("<task-notification>"):
            self.returned(when, text)
        elif origin in (None, "human"):
            self.session.add_user(when, text)

    def results(self, when: float, record: dict) -> None:
        result = record.get("toolUseResult")
        task = result.get("backgroundTaskId") if isinstance(result, dict) else None
        for block in record["message"]["content"]:
            opened = self.opened.pop(block.get("tool_use_id"), None)
            if opened and task:
                self.background[task] = opened
            elif opened:
                self.session.add_command((opened[0], when), opened[1], bool(block.get("is_error")))
                output = result.get("stdout") if isinstance(result, dict) else None
                output = output if output is not None else block.get("content")
                output = (
                    _text(output)
                    if isinstance(output, list) and self.session.notice_run
                    else output
                )
                self.session.inbox_result(
                    opened[0], opened[1], "" if block.get("is_error") else output
                )

    def returned(self, when: float, text: str) -> None:
        """A background command ends when its task notification arrives."""
        task = TASK_ID.search(text)
        opened = self.background.pop(task.group(1), None) if task else None
        if opened:
            self.session.add_command((opened[0], when), opened[1], "<status>failed" in text)
        self.session.users.append(User(when, "notify"))


def _text(content: list) -> str:
    return "".join(
        block["text"]
        for block in content
        if isinstance(block, dict)
        and block.get("type") == "text"
        and isinstance(block.get("text"), str)
    )


def read(
    path: str, now: float | None = None, *, strict: bool = False, deadline: float | None = None
) -> Session:
    reader = _Reader(
        Session("claude", os.path.basename(path).removesuffix(".jsonl")), live=now is not None
    )
    named = False
    for record in records(path, strict=strict, deadline=deadline):
        identity = record.get("sessionId")
        if strict and identity is not None and identity != reader.session.session_id:
            raise ValueError("native identity mismatch")
        named = named or identity == reader.session.session_id
        reader.record(record)
    if strict and not named:
        raise ValueError("native identity unavailable")
    if now is not None:
        for start, text in (*reader.opened.values(), *reader.background.values()):
            reader.session.add_command((start, now), text, False)
    return reader.session
