"""Expose one fixed writer as a native tool that runs each write after the operator's tap."""

from contextlib import suppress
import json
import os
from pathlib import Path
import secrets
import selectors
import shlex
import signal
import subprocess
import sys
import threading
import time

from service_actions.constants import PYTHON, PYTHON_FLAGS
from service_actions.native_gate import diagnostic, require_host
from service_actions.native_process import NATIVE_ERROR, require_sealed, sealed_pipe

from slopmeister.session import launch_identity, secret_approval

ROOT = Path(__file__).resolve().parent
MAX_INPUT = 512 * 1024
MAX_COMMAND = 65536
TIMEOUT = 330


def reply(identity, result, *, error=False):
    key = "error" if error else "result"
    message = {"jsonrpc": "2.0", "id": identity, key: result}
    print(json.dumps(message), flush=True)


def tool(why: str) -> dict:
    command = {
        "type": "string",
        "maxLength": MAX_COMMAND,
        "description": f"The approval message holds {secret_approval.MESSAGE_LIMIT} bytes as JSON. "
        "A longer write is refused with no approval request.",
    }
    return dict(
        name="run",
        description=why,
        inputSchema={
            "type": "object",
            "properties": {"command": command},
            "required": ["command"],
            "additionalProperties": False,
        },
        annotations={"readOnlyHint": False},
    )


def _prefix() -> list[str]:
    return [str(PYTHON), *PYTHON_FLAGS, str(ROOT / "entry.py"), "--output"]


def arguments(params: dict) -> tuple[list[str], str]:
    if params.get("name") != "run" or not isinstance(params.get("arguments"), dict):
        raise ValueError("ARGUMENTS_NOT_SUPPORTED")
    values = params["arguments"]
    command = values.get("command")
    if set(values) != {"command"} or not isinstance(command, str) or len(command) > MAX_COMMAND:
        raise ValueError("ARGUMENTS_NOT_SUPPORTED")
    argv = shlex.split(command)
    if argv[: len(_prefix())] != _prefix() or len(argv) < len(_prefix()) + 2:
        raise ValueError("ARGUMENTS_NOT_SUPPORTED")
    return argv, argv[len(_prefix())]


def approval(argv: list[str], binding: dict, stop: threading.Event) -> str:
    """The operator approves each write with a Home Assistant tap, never a client menu."""
    try:
        session = launch_identity.read(Path(binding["workspace"]))["task"]
        output = argv[len(_prefix())]
        # A line separator in the name would draw a line that reads like another field.
        shown = output if output.isprintable() else json.dumps(output)
        text = (
            f"Session: {session}\nAction: {ROOT.name}\nResult file: {shown}\n"
            f"{secret_approval.command_text(argv[len(_prefix()) + 1 :])}"
        )
        body = {"id": secrets.token_hex(16), "title": "Write approval: " + session, "message": text}
        size, limit = len(json.dumps(body).encode()), secret_approval.MESSAGE_LIMIT
        if size > limit:
            return f"WRITE_TOO_LONG_TO_SHOW: the approval needs {size} bytes and holds {limit}"
        settings = secret_approval.route()
        secret_approval.ask(settings, body)
        return secret_approval.decision(settings, body["id"], stop)
    except (OSError, ValueError, KeyError, TypeError, secret_approval.Unreachable) as error:
        return "WRITE_APPROVAL_UNAVAILABLE: " + str(error)


def refused(identity, decision: str) -> None:
    text = json.dumps({"result": "WRITE_NOT_APPROVED", "decision": decision})
    reply(identity, dict(content=[dict(type="text", text=text)], isError=True))


def start(request: dict, binding: dict) -> dict:
    """The tap is awaited beside the request loop, so a cancellation or a disconnect while it
    is pending still ends the request, and a later approval starts nothing."""
    require_host(ROOT, binding)
    argv, output = arguments(request.get("params", {}))
    answer, stop = {}, threading.Event()
    threading.Thread(target=_await, args=(answer, argv, binding, stop), daemon=True).start()
    return dict(
        child=None, answer=answer, stop=stop, argv=argv, identity=request["id"], output=output
    )


def _await(answer: dict, argv: list[str], binding: dict, stop: threading.Event) -> None:
    decision = "WRITE_APPROVAL_UNAVAILABLE"
    try:
        decision = approval(argv, binding, stop)
    finally:
        answer["decision"] = decision


def spawn(job: dict) -> dict:
    child = subprocess.Popen(
        job["argv"],
        stdin=subprocess.DEVNULL,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
        start_new_session=True,
    )
    return dict(job, child=child, deadline=time.monotonic() + TIMEOUT)


def stop(job: dict) -> None:
    child = job["child"]
    if child is None:
        return
    if child.poll() is None:
        try:
            os.killpg(child.pid, signal.SIGTERM)
            child.wait(timeout=5)
        except ProcessLookupError, subprocess.TimeoutExpired:
            pass
    # A leader can exit on TERM while one of its descendants keeps running.
    with suppress(ProcessLookupError):
        os.killpg(child.pid, signal.SIGKILL)
    child.wait()


def completed(job: dict, *, uncertain=False) -> None:
    status = job["child"].returncode
    value = dict(exit_code=status, result_file=job["output"])
    if uncertain:
        value["uncertain"] = True
    reply(
        job["identity"],
        dict(content=[dict(type="text", text=json.dumps(value))], isError=status != 0),
    )


def cancel(request: dict, job: dict | None) -> dict | None:
    if not job or request.get("params", {}).get("requestId") != job["identity"]:
        return job
    if job["child"] is None:
        job["stop"].set()
        refused(job["identity"], "cancelled")
    else:
        stop(job)
        completed(job, uncertain=True)
    return None


def dispatch(request: dict, binding: dict, job: dict | None) -> dict | None:
    method, identity = request.get("method"), request.get("id")
    if method == "notifications/cancelled":
        return cancel(request, job)
    if identity is None:
        return job
    if method == "initialize":
        result = dict(
            protocolVersion=request["params"]["protocolVersion"],
            capabilities={"tools": {}},
            serverInfo={"name": ROOT.name, "version": "1"},
        )
    elif method == "tools/list":
        result = {"tools": [tool(binding["why"])]}
    elif method == "tools/call" and job is None:
        return start(request, binding)
    else:
        reply(identity, {"code": -32600, "message": "REQUEST_INVALID"}, error=True)
        result = None
    if result is not None:
        reply(identity, result)
    return job


def fresh_state() -> dict:
    """The served job, the two signal flags and the input watch, shared by serve and batch."""
    return {"job": None, "handoff": False, "stopping": False, "watch": None}


def stop_signal(state: dict):
    """Raising between spawning a writer and recording it would leave the writer unowned,
    so a signal during that handoff is deferred and acted on right after it."""

    def terminate(_signal, _frame):
        if state["handoff"]:
            state["stopping"] = True
            return
        raise SystemExit(1)

    return terminate


def batch(pending: bytes, binding: dict, state: dict) -> bytes | None:
    chunk = os.read(0, MAX_INPUT)
    if not chunk:
        return None
    # The kernel queues the open of any new writer before that writer can send these bytes.
    require_sealed(state["watch"])
    pending += chunk
    if len(pending) > MAX_INPUT:
        raise ValueError("INPUT_INVALID")
    *lines, pending = pending.split(b"\n")
    for line in lines:
        try:
            request = json.loads(line)
            valid = isinstance(request, dict) and request.get("jsonrpc") == "2.0"
            if not valid or not isinstance(request.get("params", {}), dict):
                raise ValueError("INPUT_INVALID")
            if type(request.get("id")) not in (str, int, type(None)):
                raise ValueError("INPUT_INVALID")
        except ValueError, UnicodeError, RecursionError:
            reply(None, {"code": -32600, "message": "INPUT_INVALID"}, error=True)
            return None
        try:
            state["job"] = dispatch(request, binding, state["job"])
        except (ValueError, KeyError, TypeError, OSError) as error:
            message = "ARGUMENTS_NOT_SUPPORTED"
            if str(error).partition(":")[0] == NATIVE_ERROR:
                message = diagnostic(error)
            reply(request.get("id"), {"code": -32602, "message": message}, error=True)
    return pending


def settle(state: dict) -> None:
    """Start an approved writer, refuse an unapproved one, and report a job that exited or ran
    past its deadline, stopping what it left behind."""
    job = state["job"]
    if job and job["child"] is None:
        if "decision" not in job["answer"]:
            return
        if (decision := job["answer"]["decision"]) != "approved":
            refused(job["identity"], decision)
            state["job"] = None
            return
        state["handoff"] = True
        state["job"] = spawn(job)
        state["handoff"] = False
        if state["stopping"]:
            raise SystemExit(1)
    elif job and (job["child"].poll() is not None or time.monotonic() > job["deadline"]):
        expired = job["child"].poll() is None
        stop(job)
        completed(job, uncertain=expired)
        state["job"] = None


def serve(binding: dict) -> None:
    require_host(ROOT, binding)
    state = fresh_state()
    state["watch"] = sealed_pipe() if binding["tool"] == "codex" else None
    signal.signal(signal.SIGTERM, stop_signal(state))
    signal.signal(signal.SIGHUP, stop_signal(state))
    pending = b""
    poll = selectors.DefaultSelector()
    poll.register(0, selectors.EVENT_READ)
    if state["watch"] is not None:
        poll.register(state["watch"], selectors.EVENT_READ)
    try:
        while pending is not None:
            settle(state)
            if not poll.select(0.1):
                continue
            require_sealed(state["watch"])
            pending = batch(pending, binding, state)
    finally:
        poll.close()
        if state["job"]:
            stop(state["job"])


def main() -> int:
    try:
        profile = json.loads((ROOT / "config.json").read_text())
        serve(profile["native"])
    except (OSError, ValueError, KeyError, TypeError) as error:
        print(diagnostic(error), file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
