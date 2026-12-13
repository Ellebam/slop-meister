"""Read dated progress through the status entry used by dispatchers and managers."""

import argparse
from collections import Counter
from collections.abc import Iterable
from hashlib import sha256
import json
import os
from pathlib import Path
import re
import subprocess
import time
from typing import Any

from slopmeister.session import context_meter, remote_ssh, worker_status_activity
from slopmeister.session.context_agent import agent_tool
from slopmeister.session.service_actions.process import Run, invoke
from slopmeister.session.worker_status_activity import now_ms, timestamp

STATUS_LIMIT = 100
PS_LIMIT = 10_000
TIMEOUT = 15
LAST_LIMIT = 300
CHECKOUT = '"$HOME/.slopmeister/checkout"'
# A live worker Orca lists no agent for, such as one whose terminal lost its pane.
ORPHAN = "no-orca-agent"
# The activity read names its set of removed files by this hash, never by the names.
DIGEST = re.compile(r"[0-9a-f]{64}")


class ReadError(ValueError):
    """A fixed diagnostic to report without echoing command output."""


def read_json(command: list[str]) -> dict:
    try:
        value = json.loads(invoke(Run(command, dict(os.environ), timeout=TIMEOUT)))
    # A lookup that closed its output can still hang past the deadline before it exits.
    except (OSError, ValueError, TypeError, RecursionError, subprocess.TimeoutExpired) as error:
        raise ReadError("status command unavailable") from error
    if not isinstance(value, dict):
        raise ReadError("unknown status response")
    return value


def environment(value: str) -> str:
    if not remote_ssh.ALIAS.fullmatch(value) or len(value) > 64:
        raise argparse.ArgumentTypeError("invalid Orca environment alias")
    return value


def workspace_path(value: Any) -> Path:
    if not isinstance(value, str) or len(value) > 4096 or not value.isprintable():
        raise ReadError("invalid workspace path")
    path = Path(value)
    if not path.is_absolute() or not path.name or ".." in path.parts or str(path) != value:
        raise ReadError("invalid workspace path")
    return path


def path_arg(value: str) -> Path:
    try:
        return workspace_path(value)
    except ReadError as error:
        raise argparse.ArgumentTypeError(str(error)) from error


def text(value: Any, limit: int = LAST_LIMIT) -> str:
    if not isinstance(value, str):
        return ""
    return "".join(char if char.isprintable() else " " for char in value[:limit])


def minutes(stamp: int, now: int) -> int | None:
    return (now - stamp) // 60_000 if stamp else None


def orca_result(payload: dict, name: str) -> list[dict]:
    result = payload.get("result")
    if payload.get("ok") is not True or not isinstance(result, dict):
        raise ReadError("Orca status unavailable")
    rows = result.get(name)
    if result.get("truncated") is not False or not isinstance(rows, list):
        raise ReadError("incomplete Orca status")
    if len(rows) > PS_LIMIT or any(not isinstance(row, dict) for row in rows):
        raise ReadError("unknown Orca status")
    return rows


def agent_row(path: str, repo: str, agent: dict, now: int) -> dict:
    last = text(agent.get("lastAssistantMessage"))
    done = timestamp(agent.get("stateStartedAt"), now) if agent.get("state") == "done" else None
    wait = agent.get("agentWait", "unknown")
    wait_at = None
    if isinstance(wait, dict):
        if wait.get("source") in ("title", "hook", "prompt-text"):
            wait_at = timestamp(wait.get("since"), now)
            wait = "interactive"
        else:
            wait = text(wait.get("kind"), limit=40) or "unknown"
    elif wait is not None:
        wait = "unknown"
    return {
        "workspace": path,
        "repo": repo,
        "tool": text(agent_tool(agent)),
        "orcaSessionId": text(agent.get("orcaSessionId")),
        "live": agent.get("hasLivePty") is True,
        # Only an explicit false clears a stall nudge, so a missing or odd value blocks it.
        "interrupted": agent.get("interrupted") is not False,
        # The reserved orphan state is never Orca's, so an agent row cannot match a `none` member.
        "state": state if (state := text(agent.get("state"))) and state != ORPHAN else "unknown",
        "stateMinutes": minutes(timestamp(agent.get("updatedAt"), now) or 0, now),
        "wait": wait,
        "waitAt": wait_at,
        "last": last,
        "responseAt": done if last else None,
        "response": sha256(last.encode()).hexdigest() if last else None,
    }


def status_rows(payload: dict, now: int, selected: set[str] | None) -> list[dict]:
    rows = []
    for worktree in orca_result(payload, "worktrees"):
        path = worktree.get("path")
        if selected is not None and (not isinstance(path, str) or path not in selected):
            continue
        agents = worktree.get("agents")
        if not isinstance(agents, list) or any(not isinstance(agent, dict) for agent in agents):
            raise ReadError("unknown agent status")
        if not agents:
            continue
        path = str(workspace_path(path))
        repo = text(worktree.get("repo"))
        rows.extend(agent_row(path, repo, agent, now) for agent in agents)
    return rows


def _host_meter_counts(meter: dict | None, path: Path) -> dict[str, int]:
    """Local Context Meter counts per tool for one workspace, computed on its own host."""
    if meter is None:
        return {}
    found: dict[str, int] = {}
    for tool in ("claude", "codex"):
        count = context_meter.count(meter, tool, str(path))
        if count is not None:
            found[tool] = count
    return found


def _attach_meter(result: dict, paths: list[Path], meter: dict | None) -> None:
    """A failed or skipped folder read takes no count away, because the count is not read there."""
    for path in paths:
        if counts := _host_meter_counts(meter, path):
            result[str(path)] = (result.get(str(path)) or {}) | {"meter": counts}


def local_activity(paths: list[Path], *, include_meter: bool = False) -> dict:
    result = {}
    now = now_ms()
    deadline = time.monotonic() + 8
    for path in paths:
        if time.monotonic() >= deadline:
            break
        result[str(path)] = worker_status_activity.activity(path, now)
    if include_meter and paths:
        remaining = max(1.0, min(4.0, deadline + 4 - time.monotonic()))
        _attach_meter(result, paths, context_meter.read(None, timeout=remaining))
    return result


def remote_json(host: str, command: str) -> dict:
    return read_json(remote_ssh.argv(Path.home(), host, command))


def complete(stamp: object) -> bool:
    """A whole activity record: both times, each a number or null, and the digest. A paired host
    may answer with anything, so any other answer is an unread sample."""
    if not isinstance(stamp, dict) or not isinstance(stamp.get("removed"), str):
        return False
    times = [stamp.get(field, "") for field in ("notesAt", "workAt")]
    return all(value is None or type(value) is int for value in times) and bool(
        DIGEST.fullmatch(stamp["removed"])
    )


def activity(host: str, paths: list[Path], *, include_meter: bool = False) -> dict:
    if host == "local" or not paths:
        return local_activity(paths, include_meter=include_meter)
    arguments = " ".join(remote_ssh.shq(str(path)) for path in paths)
    flag = "--meter " if include_meter else ""
    try:
        command = (
            f"cd {CHECKOUT} && exec python3 -B -m slopmeister.session.worker_status "
            f"activity {flag}-- {arguments}"
        )
        return remote_json(host, command)
    except OSError, ValueError:
        return {}


def account_status(host: str, checkout: Path | None) -> dict[str, str]:
    try:
        if host == "local":
            if checkout is None:
                return {}
            command = [str(checkout / "bin/slopmeister"), "account-resume", "status", "--json"]
            payload = read_json(command)
        else:
            command = f"exec {CHECKOUT}/bin/slopmeister account-resume status --json"
            payload = remote_json(host, command)
    except OSError, ValueError:
        return {}
    return configuration_rows(payload.get("sessions"))


def configuration_rows(sessions: Any) -> dict[str, str]:
    if not isinstance(sessions, list):
        return {}
    statuses = {}
    for session in sessions:
        if not isinstance(session, dict):
            continue
        try:
            path = str(workspace_path(session.get("workspace")))
        except ReadError:
            continue
        evidence = session.get("launchConfiguration")
        if path in statuses or evidence not in ("healthy", "needs-redispatch"):
            evidence = "unknown"
        statuses[path] = evidence
    return statuses


def host_scope(payload: dict) -> dict | None:
    scope = payload["result"].get("hostScope")
    if not isinstance(scope, dict):
        return None
    result = {}
    for field in ("hostIds", "omittedHostIds"):
        ids = scope.get(field)
        result[field] = (
            [text(value) for value in ids if isinstance(value, str)]
            if isinstance(ids, list)
            else None
        )
    selectors = scope.get("omittedHostSelectors")
    if isinstance(selectors, list):
        result["omittedHostSelectors"] = [
            {"hostId": text(row.get("hostId")), "selector": text(row.get("selector")) or None}
            for row in selectors
            if isinstance(row, dict)
        ]
    return result


def add_evidence(row: dict, stamp: object, *, shared: bool, now: int) -> None:
    """Join what the worker's own host read in its folder to the Orca row of that folder."""
    answer = stamp if isinstance(stamp, dict) else {}
    record = answer if complete(answer) else {}
    # A failed or partial read must stay distinct from a read that found no dated work, and a
    # shared worktree's edits cannot be attributed to an individual agent.
    row["activityRead"] = bool(record) and not shared
    for field in ("notesAt", "workAt"):
        row[field] = timestamp(record.get(field), now) if row["activityRead"] else None
    row["removed"] = record.get("removed")
    row["agy"] = record.get("agy")
    row["hostMeter"] = answer.get("meter")
    owner = record.get("owner")
    known = isinstance(owner, str) and worker_status_activity.OWNER.fullmatch(owner)
    row["owner"] = owner if known else "unknown"
    # Orca reports no terminal for agy, so the process table on its host shows it live.
    if row["tool"] == "agy" and isinstance(row["agy"], dict) and row["agy"].get("live") is True:
        row["live"] = True


def observe(
    binary: str,
    host: str,
    selected: set[str] | None = None,
    expected: Iterable[str] = (),
) -> tuple[list[dict], dict | None]:
    """Each expected or selected workspace without an Orca agent gets an ORPHAN row while its
    folder is there, so a removed or foreign folder stays out."""
    payload = read_json(
        [
            binary,
            "worktree",
            "ps",
            "--environment",
            host,
            "--limit",
            str(PS_LIMIT),
            "--agent-wait",
            "--json",
        ]
    )
    rows = status_rows(payload, now_ms(), selected)
    counts = Counter(row["workspace"] for row in rows)
    live = Counter(row["workspace"] for row in rows if row["live"])
    # The remote read refuses more than STATUS_LIMIT paths, so agent rows keep their evidence first.
    single = [path for path in counts if 1 in (counts[path], live[path])][:STATUS_LIMIT]
    scope = host_scope(payload)
    # Orca says nothing about the agents of a host it omitted, so their absence is unknown.
    omitted = scope is not None and (
        host in (scope["omittedHostIds"] or [])
        or f"--environment {host}"
        in [row["selector"] for row in scope.get("omittedHostSelectors", [])]
    )
    wanted = () if omitted else selected if selected is not None else expected
    # The remote read refuses more than STATUS_LIMIT paths, so agent rows keep their evidence.
    missing = sorted(set(wanted) - set(counts))[: STATUS_LIMIT - len(single)]
    target_paths = [Path(path) for path in single + missing]
    # Each host counts its own workers' compactions in this one read.
    evidence = activity(host, target_paths, include_meter=True)
    now = now_ms()
    for path in missing:
        if complete(evidence.get(path)):
            rows.append(agent_row(path, "", {}, now) | {"state": ORPHAN})
    for row in rows:
        path = row["workspace"]
        add_evidence(row, evidence.get(path), shared=counts[path] > 1, now=now)
    return rows, scope


def compactions(row: dict) -> int | None:
    """The count that the worker's own host read, from its Context Meter or from agy's store."""
    # Both sources count only the live agent, so an older row of its workspace has no count.
    if not row["live"]:
        return None
    agy = row["tool"] == "agy"
    record = row.get("agy" if agy else "hostMeter")
    count = record.get("compactions" if agy else row["tool"]) if isinstance(record, dict) else None
    return count if type(count) is int and count >= 0 else None


def status(binary: str, host: str, checkout: Path | None) -> dict:
    config = account_status(host, checkout)
    healthy = [path for path, value in config.items() if value == "healthy"]
    rows, scope = observe(binary, host, None, healthy)
    counts = Counter(row["workspace"] for row in rows)
    now = now_ms()
    for row in rows:
        count = compactions(row)
        row["compactions"] = "unknown" if count is None else count
        row.pop("agy", None)
        row.pop("hostMeter", None)
        row.pop("owner", None)
        latest = max(row["notesAt"] or 0, row["workAt"] or 0, row["responseAt"] or 0)
        row["progressMinutes"] = minutes(latest, now)
        row.pop("response")
        row.pop("waitAt")
        row.pop("activityRead")
        row.pop("removed", None)
        path = row["workspace"]
        row["launchConfiguration"] = config.get(path, "unknown") if counts[path] == 1 else "unknown"
    orphaned = [
        path for path, value in config.items() if value == "needs-redispatch" and not counts[path]
    ]
    return {
        "host": host,
        "hostScope": scope,
        "workers": rows,
        "launchConfigurationMissing": orphaned,
    }
