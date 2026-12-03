"""Publish Claude's local permission wait without acting on the permission."""

from contextlib import contextmanager, suppress
from datetime import UTC, datetime
import fcntl
import json
import os
from pathlib import Path
import stat
import subprocess
import sys
import time
from uuid import UUID

from slopmeister.session.launch_identity import (
    open_nofollow,
    regular_file,
    replace_bytes,
    state_home,
)

MAX_EVENT_BYTES = 1024 * 1024
MAX_TRANSCRIPT_BYTES = 1024 * 1024
MAX_SIGNAL_BYTES = 1024
POLL_SECONDS = 0.2
PARENT_POLL_SECONDS = 1
FAILURES = (OSError, ValueError, RecursionError, subprocess.TimeoutExpired)
CLEAR_EVENTS = {
    "SessionStart", "SessionEnd", "UserPromptSubmit", "PostToolBatch", "Stop", "StopFailure",
}  # fmt: skip


def lock(descriptor: int, timeout: float | None) -> None:
    if timeout is None:
        fcntl.flock(descriptor, fcntl.LOCK_EX)
        return
    deadline = time.monotonic() + timeout
    while True:
        try:
            fcntl.flock(descriptor, fcntl.LOCK_EX | fcntl.LOCK_NB)
            return
        except BlockingIOError:
            if time.monotonic() >= deadline:
                raise
            time.sleep(0.01)


@contextmanager
def transition(path: Path, *, create: bool = True, timeout: float | None = POLL_SECONDS):
    directory = path.parent
    if directory.resolve() != directory:
        raise ValueError("linked state directory")
    if create:
        directory.mkdir(mode=0o700, parents=True, exist_ok=True)
    descriptor = open_nofollow(directory, os.O_RDONLY | os.O_DIRECTORY)
    try:
        info = os.fstat(descriptor)
        if info.st_uid != os.getuid() or stat.S_IMODE(info.st_mode) != 0o700:
            raise ValueError("unsafe state directory")
        lock(descriptor, timeout)
        yield
    finally:
        os.close(descriptor)


def object_from(data: bytes) -> dict:
    value = json.loads(data)
    if not isinstance(value, dict):
        raise ValueError("expected JSON object")
    return value


def read_signal(path: Path) -> dict | None:
    try:
        descriptor = open_nofollow(path)
    except FileNotFoundError:
        return None
    with os.fdopen(descriptor, "rb") as stream:
        info = os.fstat(stream.fileno())
        if not regular_file(info, owned=True) or stat.S_IMODE(info.st_mode) != 0o600:
            raise ValueError("unsafe signal file")
        if not 0 < info.st_size < MAX_SIGNAL_BYTES:
            raise ValueError("invalid signal length")
        value = object_from(stream.read(MAX_SIGNAL_BYTES))
    if (
        set(value) != {"session_id", "tool", "state", "since"}
        or path.name != f"claude-{value['session_id']}.json"
        or value["tool"] != "claude"
        or value["state"] not in ("waiting", "clear")
        or not isinstance(value["since"], str)
    ):
        raise ValueError("invalid signal record")
    return value


def now() -> str:
    return datetime.now(UTC).isoformat(timespec="microseconds").replace("+00:00", "Z")


def publish(path: Path, session_id: str, state: str, since: str) -> None:
    value = dict(session_id=session_id, tool="claude", state=state, since=since)
    replace_bytes(path, (json.dumps(value, separators=(",", ":")) + "\n").encode(), 0o600)


def clear(path: Path, session_id: str, wait: dict | None = None) -> None:
    with transition(path, create=wait is None):
        value = read_signal(path)
        if wait is not None and value != wait:
            return
        if value is None or value["state"] == "waiting":
            publish(path, session_id, "clear", now())


def open_transcript(event: dict, session_id: str):
    configured = Path(os.environ.get("CLAUDE_CONFIG_DIR") or Path.home() / ".claude")
    root = configured.resolve(strict=True) / "projects"
    projects = root.resolve(strict=True)
    raw = event.get("transcript_path")
    if not isinstance(raw, str):
        raise ValueError("missing transcript path")
    path = Path(raw)
    if (
        path.name != f"{session_id}.jsonl"
        or path.parent.parent not in (configured / "projects", root, projects)
        or path.parent.name == ".."
    ):
        raise ValueError("transcript outside main project store")
    descriptor = open_nofollow(projects / path.parent.name, os.O_RDONLY | os.O_DIRECTORY)
    try:
        return os.fdopen(open_nofollow(path.name, dir_fd=descriptor), "rb")
    finally:
        os.close(descriptor)


class Transcript:
    def __init__(self, stream, session_id: str, prompt_id: str):
        info = os.fstat(stream.fileno())
        if not regular_file(info, owned=True) or info.st_mode & 0o022:
            raise ValueError("unsafe transcript")
        self.stream = stream
        self.session_id = session_id
        self.prompt_id = prompt_id
        self.skip = info.st_size > MAX_TRANSCRIPT_BYTES
        stream.seek(max(0, info.st_size - MAX_TRANSCRIPT_BYTES))

    def records(self):
        data = self.stream.read(MAX_TRANSCRIPT_BYTES)
        lines = data.split(b"\n")
        if len(lines) == 1 and (self.skip or len(data) == MAX_TRANSCRIPT_BYTES):
            self.skip = True
            return
        self.stream.seek(-len(lines.pop()), os.SEEK_CUR)
        if lines and self.skip:
            del lines[0]
            self.skip = False
        for line in lines:
            with suppress(ValueError, RecursionError):
                row = object_from(line)
                if row.get("sessionId") == self.session_id and row.get("isSidechain") is False:
                    yield row


def blocks(row: dict) -> list[dict]:
    message = row.get("message")
    if not isinstance(message, dict):
        return []
    content = message.get("content")
    return [part for part in content if isinstance(part, dict)] if isinstance(content, list) else []


def calls(row: dict, kind: str, row_key: str, tool_key: str) -> set[tuple[str, str]]:
    source = row.get(row_key)
    if not isinstance(source, str):
        return set()
    return {
        (source, part[tool_key])
        for part in blocks(row)
        if part.get("type") == kind and isinstance(part.get(tool_key), str)
    }


def results(row: dict) -> set[tuple[str, str]]:
    return calls(row, "tool_result", "sourceToolAssistantUUID", "tool_use_id")


def pending_calls(transcript: Transcript) -> set[tuple[str, str]]:
    pending = set()
    for row in transcript.records():
        if row.get("type") == "assistant":
            pending.update(calls(row, "tool_use", "uuid", "id"))
        if row.get("type") != "user":
            continue
        if done := results(row):
            pending.difference_update(done)
        elif not any(part.get("type") == "tool_result" for part in blocks(row)):
            pending.clear()
    return pending


def parent_stamp(pid: int) -> bytes:
    result = subprocess.run(
        ["/bin/ps", "-p", str(pid), "-o", "stat=,lstart="],
        stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
        check=False, timeout=1,
    )  # fmt: skip
    state, _, stamp = result.stdout.strip().partition(b" ")
    return stamp.strip() if result.returncode == 0 and not state.startswith(b"Z") else b""


def disconnect() -> None:
    os.setsid()
    descriptor = os.open(os.devnull, os.O_RDWR)
    try:
        for fd in range(3):
            os.dup2(descriptor, fd)
    finally:
        os.close(descriptor)


def observe(
    transcript: Transcript,
    pending: set[tuple[str, str]],
    owner: tuple[int, bytes],
    path: Path,
    wait: dict,
) -> None:
    rejected = False
    parent_probe = time.monotonic()
    while read_signal(path) == wait:
        for row in transcript.records():
            if row.get("type") != "user" or row.get("promptId") != transcript.prompt_id:
                continue
            resolved = pending & results(row)
            if resolved:
                pending.difference_update(resolved)
                rejected |= row.get("toolDenialKind") == "user-rejected"
        if rejected and not pending:
            break
        if time.monotonic() >= parent_probe:
            if parent_stamp(owner[0]) != owner[1]:
                break
            parent_probe = time.monotonic() + PARENT_POLL_SECONDS
        time.sleep(POLL_SECONDS)
    else:
        return
    clear(path, transcript.session_id, wait)


def start(path: Path, session_id: str, event: dict, prompt_id: str) -> None:
    pid = os.getppid()
    stamp = parent_stamp(pid)
    if not stamp:
        return
    with open_transcript(event, session_id) as stream:
        transcript = Transcript(stream, session_id, prompt_id)
        pending = pending_calls(transcript)
        if not pending:
            return
        with transition(path):
            current = read_signal(path)
            if current and current["state"] == "waiting":
                return
            since = now()
            if os.fork():
                publish(path, session_id, "waiting", since)
                return
        run_reader(transcript, pending, (pid, stamp), path, since)


def run_reader(
    transcript: Transcript,
    pending: set[tuple[str, str]],
    owner: tuple[int, bytes],
    path: Path,
    since: str,
) -> None:
    try:
        disconnect()
        wait = dict(session_id=transcript.session_id, tool="claude", state="waiting", since=since)
        # A slow publish must finish before the detached reader checks its generation.
        with transition(path, create=False, timeout=None):
            owned = read_signal(path) == wait
        if owned:
            observe(transcript, pending, owner, path, wait)
    finally:
        os._exit(0)


def main() -> None:
    with suppress(*FAILURES):
        data = sys.stdin.buffer.read(MAX_EVENT_BYTES + 1)
        if len(data) > MAX_EVENT_BYTES:
            return
        event = object_from(data)
        session_id = event.get("session_id")
        if (
            not isinstance(session_id, str)
            or str(UUID(session_id)) != session_id
            or "agent_id" in event
        ):
            return
        path = state_home() / "slopmeister/prompt-signals" / f"claude-{session_id}.json"
        name, prompt_id = event.get("hook_event_name"), event.get("prompt_id")
        if name == "Notification" and event.get("notification_type") == "permission_prompt":
            if isinstance(prompt_id, str) and prompt_id:
                start(path, session_id, event, prompt_id)
        elif isinstance(name, str) and name in CLEAR_EVENTS:
            clear(path, session_id)


if __name__ == "__main__":
    main()
