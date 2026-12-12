"""Tests for fast worker-to-manager communication helper (slopmeister.session.comm)."""

import json
import os
from pathlib import Path
import stat
import subprocess
import sys

import pytest

ROOT = Path(__file__).resolve().parents[3]
SCRIPT = ROOT / "src" / "skills" / "plot-session" / "scripts" / "comm.py"


def _write_fake_orca(tmp_path: Path, body: str) -> Path:
    binary = tmp_path / "fake-orca"
    binary.write_text("#!/usr/bin/env python3\n" + body)
    binary.chmod(stat.S_IRWXU)
    return binary


def _make_workspace(tmp_path: Path, manager_run: str = "mac:bot:Lead") -> Path:
    workspace = tmp_path / "work"
    workspace.mkdir()
    config = workspace / ".slopmeister-config"
    config.mkdir(mode=0o700)
    state = config / "state.json"
    state.write_text(json.dumps({"manager_run": manager_run, "worktree": str(workspace)}))
    state.chmod(0o600)
    return workspace


def _run_comm(
    workspace: Path,
    fake_orca: Path,
    args: list[str],
    *,
    handle: str = "term_abc123",
    stdin: str = "",
) -> tuple[int, dict]:
    env = {
        "PATH": os.environ.get("PATH", ""),
        "HOME": str(workspace.parent),
        "ORCA_TERMINAL_HANDLE": handle,
        "PLOT_SESSION_ORCA": str(fake_orca),
    }
    proc = subprocess.run(
        [sys.executable, str(SCRIPT), *args],
        cwd=workspace,
        env=env,
        input=stdin,
        text=True,
        capture_output=True,
        timeout=15,
        check=False,
    )
    return proc.returncode, json.loads(proc.stdout)


def test_tracer_send_inline_receive_and_route_cache(tmp_path: Path) -> None:
    workspace = _make_workspace(tmp_path)
    log_path = tmp_path / "calls.jsonl"
    fake = _write_fake_orca(
        tmp_path,
        f"""
import json, sys
args = sys.argv[1:]
body = sys.stdin.read() if "--body-file" in args else ""
with open({str(log_path)!r}, "a") as fh:
    fh.write(json.dumps({{"args": args, "body": body}}) + "\\n")
sub = args[1] if len(args) > 1 else ""
if sub == "run-current":
    print(json.dumps({{"ok": True, "result": {{"runId": "run_own111"}}}}))
elif sub == "send":
    res = {{
        "message": {{"id": "msg_sent1", "to": "bot:Lead"}},
        "server": "mac",
        "mutation": {{"requestId": "req_send1", "replayed": False}},
    }}
    print(json.dumps({{"ok": True, "result": res}}))
elif sub == "check":
    print(json.dumps({{"_keepalive": True, "elapsedMs": 100}}), file=sys.stderr)
    msgs = [
        {{
            "id": "msg_old0",
            "from_handle": "orca_session_id:Lead",
            "type": "handoff",
            "subject": "Earlier",
            "body": "earlier body",
            "pointer_pty_id": "secret-noise",
        }},
        {{
            "id": "msg_rep1",
            "from_handle": "orca_session_id:Lead",
            "type": "handoff",
            "subject": "Cleared",
            "body": "Push CLEARED at deadbeef",
            "delivery_contract": "noisy",
        }},
    ]
    print(json.dumps({{
        "ok": True,
        "result": {{"requestId": "req_chk1", "truncated": False, "messages": msgs}},
    }}))
""",
    )
    rc, out = _run_comm(
        workspace,
        fake,
        ["send", "--subject", "Push gate", "--body", "head deadbeef", "--wait-ms", "5000"],
    )
    assert rc == 0
    assert out["ok"] is True
    assert out["sent"] is True
    assert out["message_id"] == "msg_sent1"
    assert out["send_request_id"] == "req_send1"
    assert out["check_request_id"] == "req_chk1"
    assert out["timed_out"] is False
    assert [m["id"] for m in out["received"]] == ["msg_old0", "msg_rep1"]
    assert set(out["received"][0]) == {"id", "from", "type", "subject", "body"}

    # Second send with same handle must skip run-current using the route cache.
    rc2, out2 = _run_comm(
        workspace, fake, ["send", "--subject", "Follow up", "--body", "ok", "--wait-ms", "5000"]
    )
    assert rc2 == 0 and out2["sent"] is True
    calls = [json.loads(line)["args"] for line in log_path.read_text().splitlines()]
    assert sum(1 for c in calls if c[:2] == ["orchestration", "run-current"]) == 1
    send_args = next(c for c in calls if c[:2] == ["orchestration", "send"])
    assert "--on" in send_args and "mac" in send_args and "bot:Lead" in send_args


def test_send_timeout_fallback_and_handle_change_invalidates_cache(tmp_path: Path) -> None:
    workspace = _make_workspace(tmp_path)
    log_path = tmp_path / "calls.jsonl"
    fake = _write_fake_orca(
        tmp_path,
        f"""
import json, sys
args = sys.argv[1:]
with open({str(log_path)!r}, "a") as fh:
    fh.write(json.dumps(args) + "\\n")
sub = args[1]
if sub == "run-current":
    h = args[args.index("--from") + 1]
    print(json.dumps({{"ok": True, "result": {{"runId": "run_" + h[-3:]}}}}))
elif sub == "send":
    res = {{"messageId": "msg_s2", "mutation": {{"requestId": "req_s2"}}}}
    print(json.dumps({{"ok": True, "result": res}}))
elif sub == "check":
    res = {{"requestId": "req_c2", "messages": [], "timedOut": True}}
    print(json.dumps({{"ok": True, "result": res}}))
""",
    )
    rc, out = _run_comm(
        workspace,
        fake,
        ["send", "--subject", "Question", "--body", "pick A or B"],
        handle="term_111",
    )
    assert rc == 0
    assert out["ok"] is True
    assert out["sent"] is True
    assert out["timed_out"] is True
    assert out["received"] == []
    assert out["send_request_id"] == "req_s2"
    assert out["check_request_id"] == "req_c2"

    # Redispatched terminal handle must re-query run-current.
    rc2, _ = _run_comm(
        workspace, fake, ["send", "--subject", "Question 2", "--body", "hi"], handle="term_222"
    )
    assert rc2 == 0
    calls = [json.loads(line) for line in log_path.read_text().splitlines()]
    assert sum(1 for c in calls if c[:2] == ["orchestration", "run-current"]) == 2
    check_runs = [c[c.index("--run") + 1] for c in calls if c[:2] == ["orchestration", "check"]]
    assert check_runs == ["run_111", "run_222"]


@pytest.mark.parametrize(
    ("mode", "expected_sent", "expected_req"),
    [
        ("refused_clean", False, None),
        ("ambiguous_with_req", "unknown", "req_ambig9"),
        ("ambiguous_crash", "unknown", None),
        ("send_ok_check_err", True, "req_ok7"),
    ],
)
def test_send_three_state_outcomes_never_resend(
    tmp_path: Path, mode: str, expected_sent: bool | str, expected_req: str | None
) -> None:
    workspace = _make_workspace(tmp_path)
    log_path = tmp_path / "calls.jsonl"
    fake = _write_fake_orca(
        tmp_path,
        f"""
import json, sys
args = sys.argv[1:]
with open({str(log_path)!r}, "a") as fh:
    fh.write(json.dumps(args) + "\\n")
sub = args[1]
mode = {mode!r}
if sub == "run-current":
    print(json.dumps({{"ok": True, "result": {{"runId": "run_own1"}}}}))
elif sub == "send":
    if mode == "refused_clean":
        err = {{"code": "invalid_target", "message": "unknown bot"}}
        print(json.dumps({{"ok": False, "error": err}}))
        sys.exit(1)
    elif mode == "ambiguous_with_req":
        err = {{
            "code": "timeout",
            "message": "relay timed out",
            "data": {{"orchestrationRequestId": "req_ambig9"}},
        }}
        print(json.dumps({{"ok": False, "error": err}}))
        sys.exit(1)
    elif mode == "ambiguous_crash":
        print("not json at all")
        sys.exit(2)
    else:
        res = {{"messageId": "msg_ok7", "mutation": {{"requestId": "req_ok7"}}}}
        print(json.dumps({{"ok": True, "result": res}}))
elif sub == "check":
    err = {{"code": "disconnected", "message": "socket closed"}}
    print(json.dumps({{"ok": False, "error": err}}))
    sys.exit(1)
""",
    )
    rc, out = _run_comm(
        workspace, fake, ["send", "--subject", "S", "--body", "B", "--retry-request", "req_prev"]
    )
    assert rc == 1
    assert out["ok"] is False
    assert out["sent"] == expected_sent
    assert out["send_request_id"] == expected_req
    calls = [json.loads(line) for line in log_path.read_text().splitlines()]
    send_calls = [c for c in calls if c[:2] == ["orchestration", "send"]]
    assert len(send_calls) == 1
    assert "--retry-request" in send_calls[0] and "req_prev" in send_calls[0]
    if expected_sent is True:
        assert out["message_id"] == "msg_ok7"
        assert "check_error" in out
    else:
        assert not any(c[:2] == ["orchestration", "check"] for c in calls)


def test_malformed_envelope_after_consuming_check_preserves_check_request_id(
    tmp_path: Path,
) -> None:
    workspace = _make_workspace(tmp_path)
    fake = _write_fake_orca(
        tmp_path,
        """
import json, sys
sub = sys.argv[2]
if sub == "run-current":
    print(json.dumps({"ok": True, "result": {"runId": "run_own1"}}))
elif sub == "send":
    res = {"messageId": "msg_ok8", "mutation": {"requestId": "req_s8"}}
    print(json.dumps({"ok": True, "result": res}))
elif sub == "check":
    print(json.dumps({
        "ok": True,
        "result": {
            "requestId": "req_chk_recover8",
            "truncated": False,
            "messages": [{"id": 12345, "body": ["corrupt-secret-raw-payload"]}]
        }
    }))
""",
    )
    rc, out = _run_comm(workspace, fake, ["send", "--subject", "S", "--body", "B"])
    assert rc == 1
    assert out["ok"] is False
    assert out["sent"] is True
    assert out["send_request_id"] == "req_s8"
    assert out["check_request_id"] == "req_chk_recover8"
    assert out["received"] == []
    assert "corrupt-secret-raw-payload" not in json.dumps(out)


def test_malformed_utf8_check_preserves_confirmed_send_receipt(tmp_path: Path) -> None:
    workspace = _make_workspace(tmp_path)
    log_path = tmp_path / "calls.jsonl"
    fake = _write_fake_orca(
        tmp_path,
        f"""
import json, sys
sub = sys.argv[2]
with open({str(log_path)!r}, "a") as fh:
    fh.write(sub + "\\n")
if sub == "run-current":
    print(json.dumps({{"ok": True, "result": {{"runId": "run_own1"}}}}))
elif sub == "send":
    res = {{"message": {{"id": "msg_u8"}}, "mutation": {{"requestId": "req_u8"}}}}
    print(json.dumps({{"ok": True, "result": res}}))
elif sub == "check":
    sys.stdout.buffer.write(b"\\xff\\xfe\\xfd")
""",
    )
    rc, out = _run_comm(workspace, fake, ["send", "--subject", "S", "--body", "B"])
    assert rc == 1
    assert out["ok"] is False
    assert out["sent"] is True
    assert out["message_id"] == "msg_u8"
    assert out["send_request_id"] == "req_u8"
    assert out["check_request_id"] is None
    assert "UTF-8" in out["check_error"]
    assert log_path.read_text().splitlines().count("send") == 1
