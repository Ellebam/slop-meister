"""Fast worker-to-manager communication over Orca mail, replacing multi-step send/check turns."""

import argparse
import json
import os
from pathlib import Path
import subprocess
import sys

from slopmeister.session import comm_bot, comm_wire, launch_identity, prompt_record

MESSAGE_TYPES = ("status", "question", "handoff", "escalation")
DEFAULT_WAIT_MS = 25_000
MAX_WAIT_MS = 30_000
RUN_TIMEOUT = 10
CACHE_RELATIVE = Path(".slopmeister-tmp/comm-route.json")


def _state_manager(workspace: Path) -> str:
    """Read saved manager_run from a git worktree or directory session state.json."""
    candidates = [workspace / ".slopmeister-config/state.json"]
    git_dir = subprocess.run(
        ["git", "-C", str(workspace), "rev-parse", "--absolute-git-dir"],
        capture_output=True,
        text=True,
        timeout=5,
        check=False,
    )
    if git_dir.returncode == 0 and git_dir.stdout.strip():
        candidates.insert(0, Path(git_dir.stdout.strip()) / "slopmeister-config/state.json")
    for path in candidates:
        if path.exists():
            state = launch_identity.private_json(path, "session state")
            target = state.get("manager_run")
            if isinstance(target, str) and target:
                return target
    raise comm_wire.CommError("no manager_run in saved session state; pass --to explicitly")


def _cached_run(workspace: Path, handle: str, binary: str) -> str:
    cache_path = workspace / CACHE_RELATIVE
    try:
        cached = launch_identity.private_json(cache_path, "comm route cache")
    except FileNotFoundError, OSError, ValueError:
        cached = {}
    if cached.get("handle") == handle and comm_wire.RUN_ID.fullmatch(str(cached.get("run_id", ""))):
        return cached["run_id"]
    proc = subprocess.run(
        [binary, "orchestration", "run-current", "--from", handle, "--json"],
        env=prompt_record.local_env(),
        capture_output=True,
        text=True,
        timeout=RUN_TIMEOUT,
        check=False,
    )
    parsed = comm_wire.parse_json_output(proc.stdout)
    run_id = (parsed or {}).get("result", {}).get("runId") if isinstance(parsed, dict) else None
    bad_run = (
        proc.returncode != 0
        or not isinstance(run_id, str)
        or not comm_wire.RUN_ID.fullmatch(run_id)
    )
    if bad_run:
        raise comm_wire.CommError("failed to resolve current Orca Run for terminal")
    cache_path.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
    launch_identity.replace_bytes(
        cache_path, json.dumps({"handle": handle, "run_id": run_id}).encode(), mode=0o600
    )
    return run_id


def _project_messages(result: dict) -> list[dict]:
    if result.get("truncated") is True:
        raise comm_wire.CommError("inbox response truncated")
    rows = result.get("messages")
    if not isinstance(rows, list):
        raise comm_wire.CommError("malformed inbox message list")
    projected: list[dict] = []
    for row in rows:
        if not isinstance(row, dict):
            raise comm_wire.CommError("malformed inbox envelope")
        msg_id, body = row.get("id"), row.get("body")
        sender = row.get("from_handle", row.get("from"))
        kind, subject = row.get("type"), row.get("subject")
        valid = (
            isinstance(msg_id, str)
            and isinstance(body, str)
            and (sender is None or isinstance(sender, str))
            and (kind is None or isinstance(kind, str))
            and (subject is None or isinstance(subject, str))
        )
        if not valid:
            raise comm_wire.CommError("malformed inbox envelope")
        projected.append(
            {"id": msg_id, "from": sender, "type": kind, "subject": subject, "body": body}
        )
    return projected


def _decode_check(returncode: int, payload: dict | None) -> tuple[bool, dict]:
    check_req = comm_wire.request_id(payload)
    result = payload.get("result") if isinstance(payload, dict) else None
    if returncode != 0 or not isinstance(payload, dict) or payload.get("ok") is not True:
        return False, {"check_request_id": check_req, "check_error": "inbox check failed"}
    if not isinstance(result, dict):
        return False, {"check_request_id": check_req, "check_error": "malformed inbox result"}
    try:
        received = _project_messages(result)
    except comm_wire.CommError:
        return False, {
            "check_request_id": check_req,
            "check_error": "malformed inbox envelope; recover batch with --retry-request",
        }
    return True, {
        "check_request_id": check_req,
        "received": received,
        "timed_out": bool(result.get("timedOut")) and not received,
    }


def _wait_reply(binary: str, handle: str, run_id: str, wait_ms: int) -> tuple[bool, dict]:
    cmd = [
        binary,
        "orchestration",
        "check",
        "--terminal",
        handle,
        "--run",
        run_id,
        "--wait",
        "--timeout-ms",
        str(wait_ms),
        "--json",
        "--full",
    ]
    try:
        proc = subprocess.run(
            cmd,
            env=prompt_record.local_env(),
            capture_output=True,
            timeout=wait_ms / 1000 + 10,
            check=False,
        )
        stdout = proc.stdout.decode("utf-8")
    except OSError, subprocess.TimeoutExpired:
        return False, {"check_request_id": None, "check_error": "inbox check timed out or failed"}
    except UnicodeDecodeError:
        return False, {"check_request_id": None, "check_error": "inbox check invalid UTF-8"}
    return _decode_check(proc.returncode, comm_wire.parse_json_output(stdout))


def _send_command(args: argparse.Namespace, handle: str, target_spec: str) -> list[str]:
    route_args, to_arg, is_bot = comm_wire.parse_target(target_spec)
    msg_type = args.type or ("status" if is_bot else None)
    cmd = ["orchestration", "send", *route_args, "--from", handle, "--to", to_arg]
    if msg_type:
        cmd += ["--type", msg_type]
    if args.retry_request:
        cmd += ["--retry-request", args.retry_request]
    return [*cmd, "--subject", args.subject, "--body-file", "-", "--json", "--full"]


def run_send(args: argparse.Namespace) -> tuple[int, dict]:
    workspace = Path(args.workspace).resolve()
    handle = os.environ.get("ORCA_TERMINAL_HANDLE", "")
    if not comm_wire.HANDLE.fullmatch(handle):
        raise comm_wire.CommError("valid ORCA_TERMINAL_HANDLE is required")
    if not 0 <= args.wait_ms <= MAX_WAIT_MS:
        raise comm_wire.CommError(f"--wait-ms must be between 0 and {MAX_WAIT_MS}")
    if args.retry_request and not comm_wire.RETRY_ID.fullmatch(args.retry_request):
        raise comm_wire.CommError("invalid --retry-request identifier")
    binary = comm_wire.orca_binary()
    body = comm_wire.read_body(args.body, args.body_file)
    cmd = _send_command(args, handle, args.to or _state_manager(workspace))
    own_run = _cached_run(workspace, handle, binary) if args.wait_ms > 0 else ""

    sent, msg_id, send_req, error = comm_wire.send_once(binary, cmd, body)
    base = {
        "ok": False,
        "sent": sent,
        "message_id": msg_id,
        "send_request_id": send_req,
        "check_request_id": None,
        "received": [],
        "timed_out": False,
    }
    if sent is not True:
        return 1, base | {"error": error}
    if args.wait_ms == 0:
        return 0, base | {"ok": True}
    ok, reply = _wait_reply(binary, handle, own_run, args.wait_ms)
    return (0, base | {"ok": True, **reply}) if ok else (1, base | reply)


def build_parser() -> argparse.ArgumentParser:
    cli = argparse.ArgumentParser(description=__doc__)
    sub = cli.add_subparsers(dest="operation", required=True)
    sender = sub.add_parser("send", help="Send one message and optionally wait inline for reply")
    sender.add_argument("--workspace", default=".")
    sender.add_argument("--to", help="Recipient (defaults to saved state.json manager_run)")
    sender.add_argument("--subject", required=True)
    sender.add_argument("--body")
    sender.add_argument("--body-file")
    sender.add_argument("--type", choices=MESSAGE_TYPES)
    sender.add_argument("--wait-ms", type=int, default=DEFAULT_WAIT_MS)
    sender.add_argument("--retry-request")
    comm_bot.register_subcommands(sub)
    return cli


def main(argv: list[str]) -> int:
    try:
        args = build_parser().parse_args(argv)
        code, output = run_send(args) if args.operation == "send" else comm_bot.dispatch(args)
    except (comm_wire.CommError, OSError, ValueError) as error:
        print(json.dumps({"ok": False, "cleared": False, "sent": False, "error": str(error)}))
        return 1
    print(json.dumps(output))
    return code


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
