"""Confirm delivery from the process, its directory and the kickoff in the session record."""

from __future__ import annotations

from collections.abc import Iterator
from datetime import UTC, datetime, timedelta
import json
import os
from pathlib import Path
import re
import subprocess
import time

from slopmeister.agy import launch as agy
from slopmeister.launch import model
from slopmeister.launch.model import NC, RED, Delivery, Launch, Stop, die, shq
from slopmeister.opencode import launch as opencode
from slopmeister.threads import occupants

REGISTRATION_TIMEOUT = 30
PROCESS_POLL = 20
REGISTRATION_POLL = 15
TRANSCRIPT_POLL = 60
ROLLOUT_POLL = 120
WAIT_ENV = "SLOPMEISTER_LAUNCH_WAIT_SECONDS"
MIN_WAIT = 1
MAX_WAIT = 3600


def _lines(*messages: str) -> Stop:
    first, *rest = messages
    return Stop(1, "\n".join([f"{RED}plot-session: {first}{NC}", *rest]))


def fallback(launch: Launch, message: str) -> Stop:
    """No runnable line, a terminal that is only slow to start would run the session twice."""
    return _lines(
        message,
        f"Look at {launch.name}'s terminal before anything else, it may still be starting. Then "
        "retry the same name with --redispatch, or have the workstation skill diagnose the launch.",
    )


def inspect(message: str, hint: str) -> Stop:
    """For states where a session may already be live, relaunch advice would double it."""
    return _lines(message, f"A session may already be live, inspect before anything else: {hint}")


def parse_wait(raw: str, label: str) -> int:
    """Parse a bounded confirmation wait in seconds without risking huge-int ValueError."""
    text = raw.strip()
    if not re.fullmatch(r"[0-9]{1,4}", text) or not MIN_WAIT <= (seconds := int(text)) <= MAX_WAIT:
        raise die(f"{label} must be an integer between {MIN_WAIT} and {MAX_WAIT}")
    return seconds


def wait_budget(launch: Launch, default: int) -> int:
    """Confirmation wait budget in seconds: CLI flag > SLOPMEISTER_LAUNCH_WAIT_SECONDS > default."""
    if launch.confirm_timeout is not None:
        return launch.confirm_timeout
    raw = os.environ.get(WAIT_ENV, "").strip()
    return parse_wait(raw, WAIT_ENV) if raw else default


def _confirm_command(launch: Launch) -> str:
    if launch.directory:
        return f"bin/slopmeister plot-session {launch.plot} {launch.name} --confirm --directory"
    repo = shq(str(launch.repo or launch.repo_arg))
    return f"bin/slopmeister plot-session {repo} {launch.plot} {launch.name} --confirm"


def undelivered(launch: Launch, record: str, seconds: int) -> Stop:
    lines = [
        "kickoff undelivered, no user message equal to the kickoff appeared in "
        f"{record} within {seconds}s",
        "The process is live in its directory. A folder trust prompt means the launcher's "
        "pre-trust entry did not take, so look at the tab first. Never relaunch over the live "
        f"process. The kickoff is at {launch.kickoff_file}",
        "Once the session starts in its tab, confirm it without relaunching: "
        f"{_confirm_command(launch)} (raise the wait with --confirm-timeout or {WAIT_ENV}).",
    ]
    if launch.tool == "codex":
        lines.append("For Codex, also check the tab for a repository hooks consent prompt.")
    return _lines(*lines)


_pgrep = occupants.matching


def _pids(launch: Launch) -> list[int]:
    """Pids only, command lines carry whole kickoffs; a standalone Codex is new and carries -C."""
    if launch.tool == "claude":
        return _pgrep(model.CLAUDE_PROCESS.format(name=launch.name))
    if launch.tool == "opencode":
        return opencode.pids(launch)
    if launch.tool == "agy":
        return agy.pids(launch)
    found = []
    for pid in _pgrep(model.CODEX_PROCESS):
        if pid in launch.codex_baseline:
            continue
        text = occupants.process_text(pid, "args=")
        if text is None:
            continue
        if f"-C {launch.wt} " in text or text.endswith(f"-C {launch.wt}"):
            found.append(pid)
    return found


def _hint(launch: Launch) -> str:
    if launch.tool == "claude":
        return f"pgrep -f 'remote-control={launch.name}'"
    if launch.tool in ("opencode", "agy"):
        return f"pgrep -lx {launch.tool}"
    return f"pgrep -f '{model.CODEX_PROCESS}'"


def _one_pid(launch: Launch) -> int:
    polls = wait_budget(launch, PROCESS_POLL)
    steps = [0.0, *model.poll_steps(polls)]
    for wait in steps:
        if wait:
            model.pause(wait)
        pids = _pids(launch)
        if len(pids) > 1:
            message = f"more than one new {launch.tool} process sits in {launch.wt}"
            raise inspect(message + ", refusing to confirm either", _hint(launch))
        if pids:
            return pids[0]
    message = f"no {launch.tool} process for {launch.name} appeared within {polls}s"
    raise fallback(launch, message + ", the launch did not take")


def process(launch: Launch) -> Delivery:
    """lsof fails when the process exits meanwhile, and that race gets its own diagnosis."""
    try:
        pid = _one_pid(launch)
        cwd = occupants.cwd(pid)
    except occupants.CensusError as error:
        raise inspect(str(error), _hint(launch)) from error
    if cwd is None:
        raise fallback(
            launch, f"process {pid} exited during confirmation, the launch did not survive startup"
        )
    if cwd != os.path.realpath(launch.wt):
        message = f"process {pid} is alive but its cwd is '{cwd}', not the prepared directory"
        raise inspect(message, _hint(launch))
    return Delivery(pid)


def _registered(launch: Launch, pid: int, timeout: float = REGISTRATION_TIMEOUT) -> bool:
    env = dict(os.environ)
    if launch.claude_root:
        env["CLAUDE_CONFIG_DIR"] = str(launch.claude_root)
    else:
        env.pop("CLAUDE_CONFIG_DIR", None)
    try:
        listed = subprocess.run(
            [str(launch.claude_bin), "agents", "--json"],
            env=env,
            stdin=subprocess.DEVNULL,
            capture_output=True,
            text=True,
            timeout=timeout,
        )
    except subprocess.TimeoutExpired as error:
        if timeout < REGISTRATION_TIMEOUT:
            return False
        raise inspect("claude registration timed out", _hint(launch)) from error
    try:
        return any(agent.get("pid") == pid for agent in json.loads(listed.stdout))
    except ValueError, AttributeError, TypeError:
        return False


def _text(content: object, kind: str) -> str | None:
    if isinstance(content, str) and kind == "text":
        return content
    if isinstance(content, list):
        return "".join(
            block.get("text", "")
            for block in content
            if isinstance(block, dict) and block.get("type") == kind
        )
    return None


def _records(path: Path):
    try:
        lines = path.read_text(encoding="utf-8", errors="surrogateescape").splitlines()
    except OSError:
        return
    for line in lines:
        try:
            record = json.loads(line)
        except ValueError:
            continue
        if isinstance(record, dict):
            yield record


def _claude_record(path: Path, kickoff: str) -> bool:
    return any(
        record.get("type") == "user"
        and model.delivered(_text((record.get("message") or {}).get("content"), "text"), kickoff)
        for record in _records(path)
    )


def _claude_transcript(launch: Launch) -> Path | None:
    if not launch.claude_projects.is_dir():
        return None
    filename = f"{launch.session_id}.jsonl"
    for candidate in dict.fromkeys((str(launch.wt), os.path.realpath(launch.wt))):
        slug = re.sub(r"[^A-Za-z0-9-]", "-", candidate)
        direct = launch.claude_projects / slug / filename
        if direct.is_file():
            return direct
    return next(launch.claude_projects.rglob(filename), None)


def _wait_registered(launch: Launch, pid: int, budget: int) -> bool:
    deadline = time.monotonic() + budget
    steps = iter(model.poll_steps(budget))
    while (remaining := deadline - time.monotonic()) > 0:
        if _registered(launch, pid, min(float(REGISTRATION_TIMEOUT), remaining)):
            return True
        remaining = deadline - time.monotonic()
        step = next(steps, None)
        if step is None or remaining <= 0:
            break
        model.pause(min(step, remaining))
    return False


def claude(launch: Launch, delivery: Delivery) -> None:
    reg_budget = wait_budget(launch, REGISTRATION_POLL * 2)
    if not _wait_registered(launch, delivery.pid, reg_budget):
        raise Stop(
            1,
            f"{RED}plot-session: process {delivery.pid} is live in its directory but not yet "
            f"registered in 'claude agents' after ~{reg_budget}s.{NC}\nRegistration lag or a "
            "first-run Claude theme/security or folder trust prompt is possible, so inspect the "
            "tab first. Never relaunch over the live process. Once it starts, confirm it without "
            f"relaunching: {_confirm_command(launch)} (or raise --confirm-timeout / {WAIT_ENV}).",
        )
    transcript_budget = wait_budget(launch, TRANSCRIPT_POLL)
    deadline = time.monotonic() + transcript_budget
    steps = iter(model.poll_steps(transcript_budget))
    while True:
        found = _claude_transcript(launch)
        if found and _claude_record(found, launch.kickoff):
            delivery.evidence, delivery.session = str(found), launch.session_id
            return
        remaining = deadline - time.monotonic()
        step = next(steps, None)
        if step is None or remaining <= 0:
            break
        model.pause(min(step, remaining))
    record = f"the transcript {launch.claude_projects}/*/{launch.session_id}.jsonl"
    raise undelivered(launch, record, transcript_budget)


def _record_time(record: dict) -> float | None:
    payload = record.get("payload")
    raw = record.get("timestamp") or (
        payload.get("timestamp") if isinstance(payload, dict) else None
    )
    if not isinstance(raw, str) or not raw.strip():
        return None
    try:
        parsed = datetime.fromisoformat(raw)
    except ValueError:
        return -1.0
    return (parsed if parsed.tzinfo else parsed.replace(tzinfo=UTC)).timestamp()


def _codex_user_match(record: dict, kickoff: str, marker: float | None, missing_ok: bool) -> bool:
    payload = record.get("payload") or {}
    if record.get("type") != "response_item" or payload.get("type") != "message":
        return False
    if payload.get("role") != "user" or not model.delivered(
        _text(payload.get("content"), "input_text"), kickoff
    ):
        return False
    msg_ts = _record_time(record)
    if marker is not None and msg_ts is not None and msg_ts < marker:
        return False
    return marker is None or msg_ts is not None or missing_ok


def _codex_record(path: Path, launch: Launch, marker: float | None = None) -> bool:
    records = list(_records(path))
    meta = records[0] if records else None
    cwd = (meta.get("payload") or {}).get("cwd") if meta else None
    if not meta or meta.get("type") != "session_meta":
        return False
    if cwd not in (str(launch.wt), os.path.realpath(launch.wt)):
        return False
    meta_ts = _record_time(meta)
    if marker is not None and meta_ts is not None and meta_ts < marker:
        return False
    missing_ok = meta_ts is not None or not any(_record_time(r) is not None for r in records)
    return any(_codex_user_match(r, launch.kickoff, marker, missing_ok) for r in records)


def _recent_rollouts(paths, marker: float) -> list[Path]:
    found: list[tuple[float, Path]] = []
    for path in paths:
        try:
            mtime = path.stat().st_mtime
        except OSError:
            continue
        if mtime > marker:
            found.append((mtime, path))
    found.sort(key=lambda item: item[0], reverse=True)
    return [path for _, path in found]


def _codex_candidates(sessions: Path, marker: float) -> Iterator[Path]:
    """Yield date-folder rollouts first (newest first), then any other recent rollouts."""
    if not sessions.is_dir():
        return
    anchor = datetime.fromtimestamp(marker, tz=UTC)
    now = datetime.now(tz=UTC)
    dates = {(anchor + timedelta(days=offset)).strftime("%Y/%m/%d") for offset in (-1, 0, 1)} | {
        now.strftime("%Y/%m/%d")
    }
    day_paths = [
        path
        for day in sorted(dates, reverse=True)
        if (folder := sessions / day).is_dir()
        for path in folder.glob("rollout-*.jsonl")
    ]
    preferred = _recent_rollouts(day_paths, marker)
    yield from preferred
    seen = set(preferred)
    for path in _recent_rollouts(sessions.rglob("rollout-*.jsonl"), marker):
        if path not in seen:
            yield path


def codex(launch: Launch, delivery: Delivery, marker: float) -> None:
    """The rollout is tied to this launch by its cwd and its age, never by record order."""
    sessions = launch.codex_home / "sessions"
    budget = wait_budget(launch, ROLLOUT_POLL)
    deadline = time.monotonic() + budget
    steps = iter(model.poll_steps(budget))
    while True:
        matches = [
            path
            for path in _codex_candidates(sessions, marker)
            if _codex_record(path, launch, marker)
        ]
        if len(matches) > 1:
            message = f"more than one Codex rollout matches {launch.wt} and kickoff, refusing"
            raise inspect(message, _hint(launch))
        if matches:
            delivery.evidence = str(matches[0])
            delivery.session = matches[0].stem.removeprefix("rollout-")[20:]
            return
        remaining = deadline - time.monotonic()
        step = next(steps, None)
        if step is None or remaining <= 0:
            break
        model.pause(min(step, remaining))
    raise undelivered(launch, f"a rollout under ~/.codex/sessions/ for cwd {launch.wt}", budget)


def _still_same_occupant(launch: Launch, pid: int) -> None:
    """Confirm the exact worker observed before polling is still the sole live occupant."""
    try:
        pids = _pids(launch)
        cwd = occupants.cwd(pid) if pids == [pid] else None
    except occupants.CensusError as error:
        raise inspect(str(error), _hint(launch)) from error
    if pids != [pid]:
        message = (
            f"worker process {pid} exited or changed during confirmation "
            f"(now {pids or 'none'}), refusing to confirm"
        )
        raise inspect(message, _hint(launch))
    if cwd != os.path.realpath(launch.wt):
        message = f"process {pid} is no longer in {launch.wt} (cwd '{cwd}'), refusing"
        raise inspect(message, _hint(launch))


def deliver(launch: Launch, marker: float) -> Delivery:
    """The selected tool's own record proves the kickoff, never the process alone."""
    delivery = process(launch)
    if launch.tool == "claude":
        claude(launch, delivery)
    elif launch.tool == "opencode":
        opencode.confirm(launch, delivery, marker, wait=wait_budget(launch, opencode.SESSION_POLL))
    elif launch.tool == "agy":
        agy.confirm(launch, delivery, marker, wait=wait_budget(launch, agy.SESSION_POLL))
    else:
        codex(launch, delivery, marker)
    _still_same_occupant(launch, delivery.pid)
    return delivery
