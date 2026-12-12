"""Read selected native fields. Transcript text never leaves these readers."""

from dataclasses import dataclass
from datetime import datetime
import json
from pathlib import Path
import re

from slopmeister.threads.census import after_compaction, vault
from slopmeister.threads.census.records import (
    Compaction,
    Request,
    Session,
    label,
    mapping,
    number,
    records,
    stamp,
    total,
)
from slopmeister.workstation.kickoff import has_goal

CLAUDE_HINTS = (
    '"usage"',
    '"tool_use"',
    "compact_boundary",
    '"error"',
    '"user"',
    '"queued_command"',
)
CODEX_HINTS = (
    '"token_count"',
    '"compacted"',
    '"session_meta"',
    '"turn_context"',
    '"user"',
    '"apply_patch"',
    '"custom_tool_call',
    '"function_call',
)
# The file-changing tools of each client, which tell an edit helper from a read-only sweep.
CLAUDE_EDITS = frozenset({"Edit", "Write", "MultiEdit", "NotebookEdit"})
CODEX_EDIT = "apply_patch"
PASTED = re.compile(r"^\s*<pasted_content[^>]*>\s*")
REVIEW_HISTORY = re.compile(r"^(The following is the Codex agent h|\[\d+\] (assistant|tool))")
NOTICE = re.compile(r"^You have \d+ orchestration message")
# Relay prefixes come from plot-session/manage.md and the managers' decision messages.
RELAY = re.compile(r"^(\[relay|Manager decision|Dispatcher relay|Operator order, rel)")
# Approval stops in a failed Claude tool result, by the client's own wording. Only a fixed
# cause label leaves the reader. Classifier categories outside this list count as auto:other.
CLASSIFIER_CATEGORIES = frozenset(
    {
        "Auto-Mode Bypass",
        "Destructive or Unwanted Actions",
        "External System Writes",
        "Merge Without Review",
        "Unauthorized Access",
        "Undermining Oversight",
        "Unsanctioned Communication",
    }
)
STOP_CAUSES = (
    (re.compile(r"auto mode classifier\. Reason: \[([^\]]{1,60})\]"), "auto:{}"),
    (re.compile(r"auto mode classifier\. Reason: The server-side"), "auto:unexplained"),
    (
        re.compile(r"no verdict for \w+: auto mode reviewed this call without its leading cd"),
        "auto:no-verdict-leading-cd",
    ),
    (re.compile(r"gave no verdict \(error\)"), "auto:no-verdict-error"),
    (re.compile(r"built-in Claude Code safety check"), "builtin-safety"),
    (
        re.compile(r"^(Error: )?Permission to use \w+ (with command .*)?has been denied"),
        "settings-deny",
    ),
    (re.compile(r"User rejected tool use|The user doesn.t want to proceed"), "user-rejected"),
    (re.compile(r"Blocked: sleep"), "harness-sleep-block"),
    (re.compile(r"CERTIFICATE_ACCESS_FAILED"), "route:service-cert"),
)
# The causes appear in the first lines of a result.
STOP_PREFIX = 600
CLAUDE_INJECTED = (
    "<bash-",
    "<local-command",
    "[Request interrupted",
    "<task-notification",
    "<system-reminder",
    "This session is being continued",
)


def _kind(session: Session, timestamp: datetime | None, text: str) -> str:
    """Classify one prompt and keep only its kind. The text stays here."""
    text = PASTED.sub("", text).lstrip()
    if session.role == "review" or REVIEW_HISTORY.match(text):
        kind = "autoreview"
    elif NOTICE.match(text):
        kind = "notice"
    elif RELAY.match(text):
        kind = "relay"
    else:
        started = any(seen != "autoreview" for _, seen in session.messages)
        kind = "operator" if started else "kickoff"
        session.goal = session.goal or (kind == "kickoff" and has_goal(text))
    session.messages.append((timestamp, kind))
    return kind


def _claude_prompt(record: dict, session: Session) -> str | None:
    origin = mapping(record.get("origin")).get("kind")
    automatic = (
        record.get("isSidechain")
        or record.get("isMeta")
        or "toolUseResult" in record
        or origin in ("task-notification", "peer")
        or record.get("turnOrigin") == "task_notification"
    )
    content = mapping(record.get("message")).get("content")
    if isinstance(content, list):
        automatic = automatic or any(mapping(part).get("type") == "tool_result" for part in content)
        content = " ".join(
            str(mapping(part).get("text", ""))
            for part in content
            if mapping(part).get("type") == "text"
        )
    if automatic or not isinstance(content, str) or not content.strip():
        return None
    if content.startswith(CLAUDE_INJECTED):
        return None
    return _kind(session, stamp(record.get("timestamp")), content)


def _claude_stops(record: dict, session: Session) -> None:
    content = mapping(record.get("message")).get("content")
    for part in map(mapping, content if isinstance(content, list) else []):
        if part.get("type") != "tool_result" or part.get("is_error") is not True:
            continue
        value = part.get("content")
        items = value if isinstance(value, list) else []
        text = (
            value
            if isinstance(value, str)
            else " ".join(str(mapping(item).get("text", "")) for item in items)
        )
        for pattern, cause in STOP_CAUSES:
            if found := pattern.search(text[:STOP_PREFIX]):
                known = [g if g in CLASSIFIER_CATEGORIES else "other" for g in found.groups()]
                session.stops.append((stamp(record.get("timestamp")), cause.format(*known)))
                break


def _claude_queued(record: dict) -> dict | None:
    """Return a prompt delivered while a turn ran in the shape of a user record."""
    attachment = mapping(record.get("attachment"))
    if (
        attachment.get("type") != "queued_command"
        or attachment.get("commandMode", "prompt") != "prompt"
    ):
        return None
    return {
        "isSidechain": record.get("isSidechain"),
        "isMeta": record.get("isMeta"),
        "turnOrigin": record.get("turnOrigin"),
        "origin": attachment.get("origin"),
        "timestamp": record.get("timestamp"),
        "message": {"content": attachment.get("prompt")},
    }


def _codex_prompt(record: dict, session: Session) -> str | None:
    payload = mapping(record.get("payload"))
    if payload.get("type") != "message" or payload.get("role") != "user":
        return None
    content = payload.get("content")
    parts = content if isinstance(content, list) else []
    text = " ".join(str(mapping(part).get("text", "")) for part in parts)
    if not text.strip() or PASTED.sub("", text).startswith(("# AGENTS.md", "<")):
        return None
    return _kind(session, stamp(record.get("timestamp")), text)


def _claude_request(record: dict, pending: bool) -> Request:
    message = mapping(record.get("message"))
    usage = mapping(message.get("usage"))
    parts = [
        number(usage.get(key))
        for key in (
            "input_tokens",
            "cache_read_input_tokens",
            "cache_creation_input_tokens",
        )
    ]
    return Request(
        stamp(record.get("timestamp")),
        total(parts),
        number(usage.get("output_tokens")),
        label(message.get("model")),
        pending,
    )


def claude(path: Path) -> Session:
    session = Session("claude", role="subagent" if path.parent.name == "subagents" else None)
    requests: dict[str, Request] = {}
    pending, trigger = False, None
    seen_tools: set[tuple[str, str]] = set()
    for record in vault.claude_records(path, session, records(path, session, CLAUDE_HINTS)):
        prompt = record if record.get("type") == "user" else _claude_queued(record)
        if prompt is record and (session.role == "subagent" or not record.get("isSidechain")):
            _claude_stops(record, session)
        if prompt is not None:
            trigger = _claude_prompt(prompt, session) or trigger
            continue
        if record.get("isSidechain") and session.role != "subagent":
            continue
        if record.get("type") != "assistant" and (
            "usage" in record or "usage" in mapping(record.get("message"))
        ):
            session.unsupported += 1
        if record.get("error") == "rate_limit":
            session.limit_hits.append(stamp(record.get("timestamp")))
        if record.get("type") == "system" and record.get("subtype") == "compact_boundary":
            meta = mapping(record.get("compactMetadata"))
            session.compactions.append(
                Compaction(
                    stamp(record.get("timestamp")),
                    number(meta.get("preTokens")),
                    number(meta.get("postTokens")),
                )
            )
            pending = True
        elif record.get("type") == "assistant":
            pending = _claude_message(record, session, requests, pending, trigger)
            session.tools.extend(after_compaction.extract(record, seen_tools))
    session.requests = list(requests.values())
    session.edited = any(tool.name in CLAUDE_EDITS for tool in session.tools)
    return session


def _claude_message(
    record: dict, session: Session, requests: dict, pending: bool, trigger: str | None
) -> bool:
    message = mapping(record.get("message"))
    if "usage" not in message or message.get("model") == "<synthetic>":
        return pending
    request = _claude_request(record, pending)
    request.trigger = trigger
    identity = label(message.get("id")) or label(record.get("uuid"))
    request.identity_known = identity is not None
    key = identity or f"unknown-{len(requests)}"
    previous = requests.get(key)
    if previous:
        request.timestamp = previous.timestamp
        request.after_compaction = previous.after_compaction
        request.trigger = previous.trigger
    requests[key] = request
    session.cwd = label(record.get("cwd")) or session.cwd
    if record.get("entrypoint") == "sdk-cli" and session.role is None:
        session.role = "exec"
    return False


@dataclass
class CodexState:
    named: bool = False
    model: str | None = None
    last_total: str | None = None
    last_context: int | None = None
    pending: Compaction | None = None
    trigger: str | None = None


def _metadata(payload: dict, session: Session) -> None:
    session.cwd = label(payload.get("cwd"))
    source = payload.get("source")
    if isinstance(source, dict) and "subagent" in source:
        subagent = mapping(source.get("subagent"))
        session.role = "review" if subagent.get("other") == "guardian" else "subagent"
    elif source == "exec":
        session.role = "exec"


def _codex_usage(record: dict, session: Session, state: CodexState) -> None:
    payload = mapping(record.get("payload"))
    timestamp = stamp(record.get("timestamp"))
    limits = mapping(payload.get("rate_limits"))
    percentages = [mapping(limits.get(key)).get("used_percent") for key in ("primary", "secondary")]
    if any(isinstance(value, int | float) and value >= 100 for value in percentages):
        session.limit_hits.append(timestamp)
    info = mapping(payload.get("info"))
    if payload.get("info") is not None and not isinstance(payload.get("info"), dict):
        session.unsupported += 1
    # A limit-only update does not report a model request.
    if not info:
        return
    last = mapping(info.get("last_token_usage"))
    if state.pending is not None and state.pending.after is None:
        state.pending.after = number(last.get("total_tokens"))
    cumulative = mapping(info.get("total_token_usage"))
    known = number(cumulative.get("input_tokens")) is not None
    current_total = json.dumps(cumulative, sort_keys=True) if known else None
    context = number(last.get("input_tokens"))
    mirror = current_total is not None and current_total == state.last_total
    state.last_total = current_total
    if mirror or context == 0:
        return
    _codex_request(last, timestamp, session, state, known)


def _codex_request(
    last: dict, timestamp: datetime | None, session: Session, state: CodexState, known: bool
) -> None:
    context = number(last.get("input_tokens"))
    request = Request(
        timestamp,
        context,
        number(last.get("output_tokens")),
        state.model,
        state.pending is not None,
        known,
        state.trigger,
    )
    session.requests.append(request)
    if state.pending is not None:
        state.pending = None
    state.last_context = context


def codex(path: Path) -> Session:
    session, state = Session("codex", key=path.stem), CodexState()
    calls = vault.Calls(session)
    for record in records(path, session, CODEX_HINTS):
        payload = mapping(record.get("payload"))
        kind = record.get("type")
        if kind != "event_msg" and (kind == "token_count" or payload.get("type") == "token_count"):
            session.unsupported += 1
        if kind == "session_meta" and not state.named:
            state.named = True
            _metadata(payload, session)
        if kind == "turn_context":
            state.model = label(payload.get("model")) or state.model
        if kind == "compacted":
            state.pending = Compaction(stamp(record.get("timestamp")), state.last_context, None)
            session.compactions.append(state.pending)
        if kind == "event_msg" and payload.get("type") == "token_count":
            _codex_usage(record, session, state)
        if kind == "response_item":
            state.trigger = _codex_prompt(record, session) or state.trigger
            session.edited = session.edited or payload.get("name") == CODEX_EDIT
            vault.codex(record, calls)
    return session


def agy(path: Path, workspace: str | None) -> Session:
    """One agy subagent conversation. agy writes no cwd into the transcript, so its store
    supplies the workspace, and a missing cache field counts as zero as in timing/agy.py."""
    session = Session("agy", cwd=workspace, role="subagent")
    for record in records(path, session, ('"PLANNER_RESPONSE"',)):
        if record.get("type") != "PLANNER_RESPONSE":
            continue
        fresh = number(record.get("input_tokens"))
        cached = number(record.get("cache_read_tokens", 0))
        context = fresh + cached if fresh is not None and cached is not None else None
        session.requests.append(
            Request(
                stamp(record.get("created_at")),
                context,
                number(record.get("output_tokens")),
                label(record.get("model")),
            )
        )
    return session
