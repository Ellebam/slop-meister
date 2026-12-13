"""Per-host context metering and automatic fail-closed redispatch of verified local workers."""

from __future__ import annotations

import argparse
from contextlib import contextmanager
from dataclasses import dataclass
import fcntl
import json
import os
from pathlib import Path
import re
import stat
import subprocess
import sys

from slopmeister.session import (
    codex_plugin_sync,
    context_meter,
    context_redispatch,
    host_meter_board,
    host_meter_notice,
    launch_identity,
    worker_status_activity,
)

OWNER = worker_status_activity.HOST_OWNER
BLOCKERS = ("Board question open:", "Window open:")
MODES = ("Mode: spine", "Mode: freeform")
MODE_LINES = 5
PLOT = re.compile(r"[a-z0-9][a-z0-9-]{0,63}")
LOCK_FILE = "host-meter.lock"
HANDLED_FILE = "host-meter-handled.json"
MAX_HANDLED = 500
KICKOFF_LIMIT = 64 * 1024
LAUNCH_TIMEOUT = 180


def _state_dir() -> Path:
    folder = launch_identity.state_home() / "slopmeister"
    folder.mkdir(mode=0o700, parents=True, exist_ok=True)
    return folder


@contextmanager
def _lock():
    path = _state_dir() / LOCK_FILE
    flags = os.O_RDWR | os.O_CREAT | os.O_NONBLOCK | os.O_NOFOLLOW
    with os.fdopen(os.open(path, flags, 0o600), "rb+") as stream:
        info = os.fstat(stream.fileno())
        safe = launch_identity.regular_file(info, owned=True)
        if not safe or stat.S_IMODE(info.st_mode) != 0o600:
            raise context_redispatch.ObservationError("host-meter lock is unsafe")
        fcntl.flock(stream.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
        yield


def _handled_path() -> Path:
    return _state_dir() / HANDLED_FILE


def _load_handled() -> list[str]:
    path = _handled_path()
    try:
        data = launch_identity.private_json(path, "host-meter handled state")
    except FileNotFoundError:
        return []
    items = data.get("sessions")
    if not isinstance(items, list) or not all(isinstance(s, str) for s in items):
        raise context_redispatch.ObservationError("invalid host-meter handled state")
    return items


def _record_handled(sessions: list[str], session_id: str) -> list[str]:
    updated = [*[s for s in sessions if s != session_id], session_id][-MAX_HANDLED:]
    payload = json.dumps({"version": 1, "sessions": updated}).encode()
    launch_identity.replace_bytes(_handled_path(), payload, mode=0o600)
    return updated


def _read_private_text(path: Path, limit: int) -> str | None:
    if path.is_symlink() or not path.exists():
        return None
    try:
        with os.fdopen(launch_identity.open_nofollow(path), "rb") as stream:
            if not launch_identity.regular_file(os.fstat(stream.fileno()), owned=True):
                return None
            return stream.read(limit).decode("utf-8", errors="replace")
    except OSError:
        return None


def _notes_verdict(workspace: Path, task: str, session_id: str) -> str | None:
    """None when owned regular notes ask for no restart of this session, else `ready` or why this
    timer cannot run the request."""
    head = worker_status_activity.notes_head(workspace / f"{task}-NOTES.md") or ""
    found, _line = worker_status_activity.notes_request(head, session_id) or (None, "")
    if found != "ready":
        return found
    if worker_status_activity.notes_values(head, worker_status_activity.OWNER_PREFIX) != [OWNER]:
        return "other-owner"
    return "open-question-or-window" if any(flag in head for flag in BLOCKERS) else found


def _git_dir(workspace: Path, flag: str) -> Path | None:
    proc = subprocess.run(
        ["git", "-C", str(workspace), "rev-parse", flag],
        capture_output=True,
        text=True,
        timeout=5,
        check=False,
    )
    if proc.returncode != 0 or not proc.stdout.strip():
        return None
    raw = Path(proc.stdout.strip())
    return raw.resolve() if raw.is_absolute() else (workspace / raw).resolve()


def _state_file(workspace: Path) -> Path | None:
    """Resolve the session's state.json inside its git dir or directory workspace."""
    candidates = [workspace / ".slopmeister-config/state.json"]
    if (workspace / ".git").exists() and (git_dir := _git_dir(workspace, "--absolute-git-dir")):
        candidates.insert(0, git_dir / "slopmeister-config/state.json")
    return next((path for path in candidates if path.exists()), None)


def _valid_state(saved: dict) -> dict | None:
    plot, directory, root_text = saved.get("plot"), saved.get("directory"), saved.get("source_root")
    valid = (
        saved.get("proof_owner") is None
        and isinstance(plot, str)
        and bool(PLOT.fullmatch(plot))
        and type(directory) is bool
        and isinstance(root_text, str)
        and bool(root_text)
    )
    if not valid:
        return None
    source_root = Path(root_text)
    if not source_root.is_dir() or not os.access(source_root / "bin/slopmeister", os.X_OK):
        return None
    return {
        "plot": plot, "directory": directory, "source_root": source_root,
        "manager_run": saved.get("manager_run"),
    }  # fmt: skip


def _worker_state(workspace: Path) -> dict | None:
    state_file = _state_file(workspace)
    if state_file is None:
        return None
    try:
        saved = launch_identity.private_json(state_file, "session state")
    except OSError, ValueError:
        return None
    return _valid_state(saved)


def _launch_state_dir(source_root: Path) -> Path:
    """Match launch/model.py state_dir: PLOT_SESSION_STATE_DIR or main checkout tmp/plot-session."""
    if override := os.environ.get("PLOT_SESSION_STATE_DIR"):
        return Path(override)
    main = _repo_root(source_root) if (source_root / ".git").exists() else None
    return (main or source_root) / "tmp/plot-session"


def _board_clear(source_root: Path, task: str) -> bool:
    """Fail-closed check that no open decision-board question exists for this worker's Run."""
    return host_meter_board.clear(
        _launch_state_dir(source_root) / f"{task}.run", _read_private_text
    )


def _original_mode(source_root: Path, task: str) -> str | None:
    text = _read_private_text(_launch_state_dir(source_root) / f"{task}.md", KICKOFF_LIMIT)
    if not text:
        return None
    lines = text.replace("\r", "").split("\n")[:MODE_LINES]
    return next((line for line in lines if line in MODES), None)


def _repo_root(workspace: Path) -> Path | None:
    common = _git_dir(workspace, "--git-common-dir")
    return common.parent if common and common.parent.is_dir() else None


def _build_request(
    workspace: Path, identity: dict, *, board_ok: bool
) -> context_redispatch.Request:
    return context_redispatch.Request(
        workspace=str(workspace),
        tool=identity["tool"],
        session_id=identity["session_id"],
        owner=OWNER,
        receiver=OWNER,
        handoff=True,
        questions_clear=board_ok,
        windows_clear=True,
    )


def _meter_for(workspace: Path, tool: str, shared_meter: dict | None) -> dict:
    if tool == "agy":
        return worker_status_activity.agy(workspace) or {}
    return shared_meter if isinstance(shared_meter, dict) else {}


def _run_launcher(argv: list[str], kickoff: str, source_root: Path) -> tuple[bool, str, str]:
    try:
        proc = subprocess.run(
            argv,
            input=kickoff,
            text=True,
            encoding="utf-8",
            errors="replace",
            cwd=str(source_root),
            capture_output=True,
            timeout=LAUNCH_TIMEOUT,
            check=False,
        )
    except subprocess.TimeoutExpired:
        return False, "redispatch-failed", "launcher timed out"
    except OSError as error:
        return False, "redispatch-failed", f"launcher failed to start: {type(error).__name__}"
    stdout = proc.stdout or ""
    if proc.returncode == 0 and "plot-session: delivered" in stdout:
        changed = re.findall(r"^plot-session: model changed from .*$", stdout, re.M)
        return True, ", ".join(["redispatched", *changed[:1]]), ""
    err = host_meter_notice.last_error_line(proc.stderr or "", proc.returncode, kickoff)
    return False, "redispatch-failed", err


def _redispatch_worker(
    workspace: Path, identity: dict, state: dict, mode: str
) -> tuple[bool, str, str]:
    source_root: Path = state["source_root"]
    binary = str(source_root / "bin/slopmeister")
    if state["directory"]:
        argv = [binary, "plot-session", state["plot"], identity["task"], "--directory"]
    else:
        repo = _repo_root(workspace)
        if repo is None:
            return False, "repository-unreadable", "repository root unreadable"
        argv = [binary, "plot-session", str(repo), state["plot"], identity["task"]]
    argv += ["--redispatch", "--tool", identity["tool"]]
    notes_path = workspace / f"{identity['task']}-NOTES.md"
    kickoff = (
        f"{mode}\n\n"
        f"Continue from your task notes at {notes_path}. "
        f"Your previous native session ({identity['session_id']}) reached the compaction limit "
        "and was automatically redispatched on this host.\n"
        "Dispatcher: bot:Dispatcher\n"
        f"Sole recovery owner: {OWNER}\n"
    )
    return _run_launcher(argv, kickoff, source_root)


def _candidate_workspaces(status: dict) -> list[Path]:
    result = status.get("result")
    if status.get("ok") is not True or not isinstance(result, dict):
        raise context_redispatch.ObservationError("Orca status unavailable")
    worktrees = result.get("worktrees")
    if result.get("truncated") is not False or not isinstance(worktrees, list):
        raise context_redispatch.ObservationError("Orca status unavailable")
    paths: list[Path] = []
    seen: set[str] = set()
    for row in worktrees:
        if not isinstance(row, dict) or not row.get("agents"):
            continue
        raw = row.get("path")
        if isinstance(raw, str) and raw not in seen:
            seen.add(raw)
            paths.append(Path(raw))
    return paths


@dataclass(frozen=True)
class Target:
    workspace: Path
    identity: dict
    state: dict


def _dispatch_verified(
    target: Target,
    meter: dict,
    request: context_redispatch.Request,
    handled: list[str],
) -> tuple[dict[str, object], list[str]]:
    # Re-verify identity, notes, board, and local Orca immediately before launch.
    session_id, task = target.identity["session_id"], target.identity["task"]
    if launch_identity.read(target.workspace, own=False)["session_id"] != session_id:
        return {"action": "stale-session"}, handled
    fresh_status = context_redispatch._status("local")
    still_ready = (
        _notes_verdict(target.workspace, task, session_id) == "ready"
        and _board_clear(target.state["source_root"], task)
        and context_redispatch.verify(meter, fresh_status, request) == "redispatch"
    )
    if not still_ready:
        return {"action": "state-changed"}, handled
    mode = _original_mode(target.state["source_root"], task)
    if mode is None:
        return {"action": "unknown-mode"}, handled
    updated = _record_handled(handled, session_id)
    ok, outcome, error = _redispatch_worker(target.workspace, target.identity, target.state, mode)
    extra = {} if ok else host_meter_notice.report_failure(target, outcome, error)
    return {"action": outcome, **extra}, updated


def _live_identity(workspace: Path) -> dict | None:
    try:
        return launch_identity.read(workspace, own=False)
    except OSError, ValueError, KeyError:
        return None


def _evaluate(
    workspace: Path,
    status: dict,
    shared_meter: dict | None,
    handled: list[str],
    *,
    dry_run: bool,
) -> tuple[dict | None, list[str]]:
    identity = _live_identity(workspace)
    reason = identity and _notes_verdict(workspace, identity["task"], identity["session_id"])
    if identity is None or reason is None:
        return None, handled
    session_id, task, tool = identity["session_id"], identity["task"], identity["tool"]
    row = {"workspace": str(workspace), "task": task, "tool": tool, "session_id": session_id}
    state = _worker_state(workspace)
    if reason == "ready" and session_id in handled:
        reason = "already-handled"
    # A worker that asked waits for this restart, so a silent skip would leave it waiting for good.
    if reason != "ready" or state is None:
        skipped = "session-state" if reason == "ready" else reason
        return row | {"action": "skipped", "reason": skipped}, handled
    target = Target(workspace, identity, state)
    board_ok = _board_clear(state["source_root"], task)
    request = _build_request(workspace, identity, board_ok=board_ok)
    meter = _meter_for(workspace, tool, shared_meter)
    verdict = context_redispatch.verify(meter, status, request)
    if verdict == "redispatch" and dry_run:
        verdict = "would-redispatch"
    if verdict != "redispatch":
        return row | {"action": verdict}, handled
    result, updated = _dispatch_verified(target, meter, request, handled)
    return row | result, updated


def _sweep_locked(*, dry_run: bool) -> dict:
    approved = [] if dry_run else codex_plugin_sync.approve_known(Path.home(), use_cache=True)
    status = context_redispatch._status("local")
    workspaces = _candidate_workspaces(status)
    shared_meter = context_meter.read(None) if workspaces else None
    handled = _load_handled()
    actions: list[dict] = []
    for workspace in workspaces:
        entry, handled = _evaluate(workspace, status, shared_meter, handled, dry_run=dry_run)
        if entry is not None:
            actions.append(entry)
    extra = {"plugin_hooks_approved": approved} if approved else {}
    return {"status": "ok", "checked": len(workspaces), "actions": actions, **extra}


def sweep(*, dry_run: bool = False) -> dict:
    try:
        with _lock():
            return _sweep_locked(dry_run=dry_run)
    except BlockingIOError:
        return {"status": "locked", "checked": 0, "actions": []}


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="command", required=True)
    runner = sub.add_parser("run", help="meter local workers and redispatch verified requests")
    runner.add_argument("--dry-run", action="store_true")
    args = parser.parse_args(argv)
    try:
        output = sweep(dry_run=args.dry_run)
    except context_redispatch.ObservationError as error:
        print(json.dumps({"status": "error", "reason": str(error)}))
        return 1
    except OSError, ValueError, subprocess.TimeoutExpired:
        print(json.dumps({"status": "error", "reason": "host-meter unavailable"}))
        return 1
    print(json.dumps(output))
    failed = any(
        item.get("action") in ("redispatch-failed", "repository-unreadable", "unknown-mode")
        for item in output["actions"]
    )
    return 1 if failed else 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
