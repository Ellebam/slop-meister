"""Shared Orca orchestration send, JSON parsing and target validation helpers for comm modules."""

import json
import os
from pathlib import Path
import re
import subprocess
import sys

from slopmeister.session import launch_identity, prompt_record, remote_ssh, worker_status_read

HANDLE = re.compile(r"term_[A-Za-z0-9_-]{1,128}")
RUN_ID = re.compile(r"run_[A-Za-z0-9_-]{1,128}")
BOT_TARGET = re.compile(r"(?:([a-z0-9][a-z0-9-]*):)?(bot:[A-Za-z][A-Za-z0-9_-]{0,63})")
RUN_TARGET = re.compile(r"run:(run_[A-Za-z0-9_-]{1,128})")
TERM_TARGET = re.compile(r"([a-z0-9][a-z0-9-]*):(term_[A-Za-z0-9_-]{1,128})")
RETRY_ID = re.compile(r"[A-Za-z0-9_.:-]{1,128}")
SEND_TIMEOUT = 15
MAX_BODY_BYTES = 256 * 1024


class CommError(ValueError):
    """Static safe diagnostic for communication failures."""


def orca_binary() -> str:
    binary = prompt_record.orca()
    if not binary:
        raise CommError("Orca CLI unavailable")
    return binary


def parse_target(target: str) -> tuple[list[str], str, bool]:
    """Return (route_flags, to_arg, is_bot) for a validated target string."""
    if match := BOT_TARGET.fullmatch(target):
        env_alias, bot = match[1], match[2]
        if env_alias and not remote_ssh.ALIAS.fullmatch(env_alias):
            raise CommError("invalid paired environment alias")
        return (["--on", env_alias] if env_alias else []), bot, True
    if match := RUN_TARGET.fullmatch(target):
        return [], f"run:{match[1]}", False
    if match := TERM_TARGET.fullmatch(target):
        env_alias, handle = match[1], match[2]
        if not remote_ssh.ALIAS.fullmatch(env_alias):
            raise CommError("invalid paired environment alias")
        return ["--on", env_alias], handle, False
    raise CommError("unsupported --to target format")


def read_body(body: str | None, body_file: str | None) -> str:
    if (body is None) == (body_file is None):
        raise CommError("provide exactly one of --body or --body-file")
    if body is not None:
        if len(body.encode()) > MAX_BODY_BYTES:
            raise CommError("message body exceeds size limit")
        return body
    assert body_file is not None
    if body_file == "-":
        raw = sys.stdin.buffer.read(MAX_BODY_BYTES + 1)
    else:
        path = Path(body_file)
        with os.fdopen(launch_identity.open_nofollow(path), "rb") as stream:
            if not launch_identity.regular_file(os.fstat(stream.fileno()), owned=True):
                raise CommError("body file must be an owned regular file")
            raw = stream.read(MAX_BODY_BYTES + 1)
    if len(raw) > MAX_BODY_BYTES:
        raise CommError("message body exceeds size limit")
    return raw.decode("utf-8")


def parse_json_output(stdout: str) -> dict | None:
    """Parse the final non-keepalive JSON object from Orca stdout."""
    text = stdout.strip()
    if not text:
        return None
    try:
        parsed = json.loads(text)
        return parsed if isinstance(parsed, dict) else None
    except ValueError:
        pass
    for line in reversed(text.splitlines()):
        try:
            item = json.loads(line)
        except ValueError:
            continue
        if isinstance(item, dict) and not item.get("_keepalive"):
            return item
    return None


def request_id(payload: dict | None) -> str | None:
    if not isinstance(payload, dict):
        return None
    result = payload.get("result")
    if isinstance(result, dict):
        mutation = result.get("mutation")
        for candidate in (
            mutation.get("requestId") if isinstance(mutation, dict) else None,
            result.get("requestId"),
            result.get("deliveryId"),
        ):
            if isinstance(candidate, str) and candidate:
                return candidate
    error = payload.get("error")
    data = error.get("data") if isinstance(error, dict) else None
    if isinstance(data, dict):
        req = data.get("orchestrationRequestId") or data.get("requestId")
        if isinstance(req, str) and req:
            return req
    top = payload.get("requestId")
    return top if isinstance(top, str) and top else None


def _message_id(result: object) -> str | None:
    if not isinstance(result, dict):
        return None
    direct = result.get("messageId")
    if isinstance(direct, str) and direct:
        return direct
    nested = result.get("message")
    found = nested.get("id") if isinstance(nested, dict) else None
    return found if isinstance(found, str) and found else None


def _classify_send(
    returncode: int, payload: dict | None
) -> tuple[bool | str, str | None, str | None, str]:
    req_id = request_id(payload)
    if returncode == 0 and isinstance(payload, dict) and payload.get("ok") is True:
        msg_id = _message_id(payload.get("result"))
        if msg_id:
            return True, msg_id, req_id, ""
        return "unknown", None, req_id, "send returned ok without messageId; outcome unknown"
    if isinstance(payload, dict) and payload.get("ok") is False and req_id is None:
        error = payload.get("error")
        data = error.get("data") if isinstance(error, dict) else None
        if not (isinstance(data, dict) and data.get("committed") is True):
            msg = error.get("message") if isinstance(error, dict) else "send refused before enqueue"
            return False, None, None, str(msg or "send refused before enqueue")
    return "unknown", None, req_id, "send outcome unknown; inspect with orchestration request-show"


def send_once(
    binary: str, cmd: list[str], body: str
) -> tuple[bool | str, str | None, str | None, str]:
    """Run orchestration send once. Returns (sent_state, message_id, request_id, error_text)."""
    try:
        proc = subprocess.run(
            [binary, *cmd],
            input=body.encode("utf-8"),
            env=prompt_record.local_env(),
            capture_output=True,
            timeout=SEND_TIMEOUT,
            check=False,
        )
        stdout = proc.stdout.decode("utf-8")
    except OSError, subprocess.TimeoutExpired, UnicodeDecodeError:
        return "unknown", None, None, "send timed out or failed; outcome unknown, inspect receipt"
    return _classify_send(proc.returncode, parse_json_output(stdout))


def _orca_json(cmd: list[str]) -> dict | None:
    binary = orca_binary()
    try:
        proc = subprocess.run(
            [binary, *cmd],
            env=prompt_record.local_env(),
            capture_output=True,
            timeout=SEND_TIMEOUT,
            check=False,
        )
        stdout = proc.stdout.decode("utf-8")
    except OSError, subprocess.TimeoutExpired, UnicodeDecodeError:
        return None
    if proc.returncode != 0:
        return None
    return parse_json_output(stdout)


def _workspace_handles(host: str, workspace: str) -> set[str]:
    env_args = ["--environment", host] if host != "local" else []
    payload = _orca_json(
        ["terminal", "list", *env_args, "--worktree", f"path:{workspace}", "--json"]
    )
    result = payload.get("result") if isinstance(payload, dict) else None
    if (
        not isinstance(payload, dict)
        or payload.get("ok") is not True
        or not isinstance(result, dict)
    ):
        raise CommError("unable to verify rostered worker terminals from Orca")
    if result.get("truncated") is True or not isinstance(result.get("terminals"), list):
        raise CommError("incomplete Orca terminal list while verifying rostered target")
    handles: set[str] = set()
    for row in result["terminals"]:
        if not isinstance(row, dict):
            continue
        handle = row.get("handle")
        if (
            row.get("worktreePath") == workspace
            and isinstance(handle, str)
            and HANDLE.fullmatch(handle)
        ):
            handles.add(handle)
    return handles


def _verify_recipient_binding(host: str, workspace: str, to_addr: str) -> None:
    handles = _workspace_handles(host, workspace)
    if not handles:
        raise CommError("no live terminal found for rostered workspace")
    if HANDLE.fullmatch(to_addr):
        if to_addr not in handles:
            raise CommError("recipient --to does not belong to the rostered workspace")
        return
    run_match = RUN_TARGET.fullmatch(to_addr)
    if not run_match:
        raise CommError("recipient --to does not belong to the rostered workspace")
    run_id = run_match[1]
    payload = _orca_json(["orchestration", "run-show", "--id", run_id, "--full", "--json"])
    run = (payload or {}).get("result", {}).get("run") if isinstance(payload, dict) else None
    valid = (
        isinstance(payload, dict)
        and payload.get("ok") is True
        and isinstance(run, dict)
        and run.get("id") == run_id
        and run.get("legacy", 0) == 0
        and run.get("coordinator_handle") in handles
    )
    if not valid:
        raise CommError("recipient run does not belong to the rostered workspace")


def check_roster(roster_path: str | None, host: str, workspace: str | None, to_addr: str) -> None:
    """Verify (host, workspace) is in roster.json and --to resolves to that workspace in Orca."""
    if not roster_path:
        return
    if not workspace:
        raise CommError("--roster check requires --workspace")
    ws = str(worker_status_read.workspace_path(workspace))
    data = launch_identity.private_json(Path(roster_path), "watch roster")
    workers = data.get("workers") if isinstance(data, dict) else None
    if not isinstance(workers, list):
        raise CommError("invalid watch roster")
    matched = any(
        isinstance(row, dict) and row.get("host") == host and row.get("workspace") == ws
        for row in workers
    )
    if not matched:
        raise CommError("workspace and host are not in the bot roster")
    _verify_recipient_binding(host, ws, to_addr)
