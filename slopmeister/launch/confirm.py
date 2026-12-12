"""Confirm delivery from the process, its directory and the kickoff in the session record."""

from __future__ import annotations

from collections.abc import Iterator
from datetime import UTC, datetime, timedelta
import json
import os
from pathlib import Path
import re
import subprocess

from slopmeister.agy import launch as agy
from slopmeister.launch import model
from slopmeister.launch.model import NC, RED, Delivery, Launch, Stop
from slopmeister.opencode import launch as opencode
from slopmeister.threads import occupants

REGISTRATION_TIMEOUT = 30
PROCESS_POLL = 20
REGISTRATION_POLL = 15
TRANSCRIPT_POLL = 60
ROLLOUT_POLL = 120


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


def undelivered(launch: Launch, record: str, seconds: int) -> Stop:
    lines = [
        "kickoff undelivered, no user message equal to the kickoff appeared in "
        f"{record} within {seconds}s",
        "The process is live in its directory. A folder trust prompt means the launcher's "
        "pre-trust entry did not take, so look at the tab first. Never relaunch over the live "
        f"process. The kickoff is at {launch.kickoff_file}",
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
    polls = PROCESS_POLL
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


def _registered(launch: Launch, pid: int) -> bool:
    env = dict(os.environ)
    if launch.claude_root:
        env["CLAUDE_CONFIG_DIR"] = str(launch.claude_root)
    else:
        env.pop("CLAUDE_CONFIG_DIR", None)
    try:
        listed = subprocess.run(
            [launch.claude_bin, "agents", "--json"],
            env=env,
            stdin=subprocess.DEVNULL,
            capture_output=True,
            text=True,
            timeout=REGISTRATION_TIMEOUT,
        )
    except subprocess.TimeoutExpired as error:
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


def claude(launch: Launch, delivery: Delivery) -> None:
    for wait in (0.0, *model.poll_steps(REGISTRATION_POLL * 2)):
        if wait:
            model.pause(wait)
        if _registered(launch, delivery.pid):
            break
    else:
        raise Stop(
            1,
            f"{RED}plot-session: process {delivery.pid} is live in its directory but not yet "
            f"registered in 'claude agents' after ~45s.{NC}\nRegistration lag is possible. If the "
            "tab shows a folder trust prompt, the launcher's pre-trust entry did not take, so "
            "inspect it there. Never relaunch over the live process.",
        )
    for wait in (0.0, *model.poll_steps(TRANSCRIPT_POLL)):
        if wait:
            model.pause(wait)
        found = _claude_transcript(launch)
        if found and _claude_record(found, launch.kickoff):
            delivery.evidence, delivery.session = str(found), launch.session_id
            return
    record = f"the transcript {launch.claude_projects}/*/{launch.session_id}.jsonl"
    raise undelivered(launch, record, TRANSCRIPT_POLL)


def _codex_record(path: Path, launch: Launch) -> bool:
    records = list(_records(path))
    meta = records[0] if records else None
    if not meta or meta.get("type") != "session_meta":
        return False
    cwd = (meta.get("payload") or {}).get("cwd")
    if cwd not in (str(launch.wt), os.path.realpath(launch.wt)):
        return False
    return any(
        record.get("type") == "response_item"
        and (record.get("payload") or {}).get("type") == "message"
        and record["payload"].get("role") == "user"
        and model.delivered(_text(record["payload"].get("content"), "input_text"), launch.kickoff)
        for record in records
    )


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
    for wait in (0.0, *model.poll_steps(ROLLOUT_POLL)):
        if wait:
            model.pause(wait)
        for path in _codex_candidates(sessions, marker):
            if _codex_record(path, launch):
                delivery.evidence = str(path)
                delivery.session = path.stem.removeprefix("rollout-")[20:]
                return
    raise undelivered(
        launch, f"a rollout under ~/.codex/sessions/ for cwd {launch.wt}", ROLLOUT_POLL
    )


def deliver(launch: Launch, marker: float) -> Delivery:
    """The selected tool's own record proves the kickoff, never the process alone."""
    delivery = process(launch)
    if launch.tool == "claude":
        claude(launch, delivery)
    elif launch.tool == "opencode":
        opencode.confirm(launch, delivery, marker)
    elif launch.tool == "agy":
        agy.confirm(launch, delivery, marker)
    else:
        codex(launch, delivery, marker)
    return delivery
