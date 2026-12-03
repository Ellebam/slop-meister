"""Broken approval routes refuse before the installed wrapper resolves or runs anything."""

import pytest

from tests.support.fakes import fake_binary
from tests.support.installed_op import PIPE, op, real_calls
from tests.support.op_session import ONE, TWO

pytestmark = pytest.mark.xdist_group("secret-approval")
DEEP_JSON = b"[" * 200_000 + b"]" * 200_000


@pytest.mark.parametrize(
    ("reply", "reason"),
    [
        (None, "denied"),
        (("/ask", 200, b""), "ask route returned an invalid reply"),
        (("/answer", 200, b""), "answer route returned an invalid reply"),
        (("/ask", 401, b"PRIVATE_RESPONSE"), "ask route refused authentication (HTTP 401)"),
        (("/answer", 401, b"PRIVATE_RESPONSE"), "answer route refused authentication (HTTP 401)"),
        (("/ask", 200, b"PRIVATE_RESPONSE"), "ask route returned an invalid reply"),
        (("/answer", 200, b"PRIVATE_RESPONSE"), "answer route returned an invalid reply"),
        (("/ask", None, b"NOT-HTTP PRIVATE_RESPONSE\r\n"), "ask route returned an invalid reply"),
        (
            ("/answer", None, b"NOT-HTTP PRIVATE_RESPONSE\r\n"),
            "answer route returned an invalid reply",
        ),
        pytest.param(
            ("/ask", 200, DEEP_JSON), "ask route returned an invalid reply", id="ask-deep_json"
        ),
        pytest.param(
            ("/answer", 200, DEEP_JSON),
            "answer route returned an invalid reply",
            id="answer-deep_json",
        ),
        pytest.param(
            ("/ask", None, b""), "ask route returned an invalid reply", id="ask-closed_connection"
        ),
        pytest.param(
            ("/answer", None, b""),
            "answer route returned an invalid reply",
            id="answer-closed_connection",
        ),
    ],
)
def test_refusal_starts_nothing(machine, tmp_path, reply, reason):
    machine.verdict = "denied"
    if reply:
        machine.replies[reply[0]] = reply[1:]
    fake_binary(tmp_path / "bin", "ssh", 'echo "SSH_STARTED"; exit 90')
    child = ["sh", "-c", PIPE, "sh", "remote-host", "consume-secret --stdin"]
    done = op(machine, "tier-two", "--", "op", "run", "--env-file=two.env", "--", *child)
    assert len(machine.asked) == 1
    assert machine.read == ([] if reply and reply[0] == "/ask" else ["/answer"])
    assert done.returncode == 1 and done.stdout == "", done.stderr
    assert reason in done.stderr and "Traceback" not in done.stderr
    if reply:
        assert "Home Assistant did not take the question" in done.stderr
        assert "timed out" not in done.stderr
    else:
        assert f"request {machine.asked[0]['id']} denied" in done.stderr
    assert all(value not in done.stderr for value in (ONE, TWO, "PRIVATE_RESPONSE", "127.0.0.1"))
    assert real_calls(machine) == []


@pytest.mark.parametrize(
    "line",
    [
        ["run", "--env-file=one.env", "--"],
        # The env file is named `--`, so the first separator is not the command's.
        ["run", "--env-file", "--", "--"],
        ["tier-two", "--"],
        ["desktop", "--", "op", "run", "--"],
    ],
)
def test_denied_inner_command_starts_nothing(machine, tmp_path, line):
    """Bug: the allowed op prefix starts a command the session's deny list refuses."""
    fake_binary(tmp_path / "bin", "gh", 'echo "GH_STARTED $*"')
    (machine.home / "--").write_text("DEMO=op://Everyday/Item/credential\n")
    done = op(machine, *line, "gh", "auth", "token")
    assert done.returncode == 1 and done.stdout == "", done.stderr
    assert "gh auth token is denied in this session, also inside op " in done.stderr
    assert real_calls(machine) == [] and machine.asked == []


def test_near_miss_of_a_denied_prefix_still_runs_unasked(machine, tmp_path):
    """Bug: the check refuses a command that only starts like a denied one, here `gh auth token`."""
    fake_binary(tmp_path / "bin", "gh", 'echo "GH_STARTED $*"')
    done = op(machine, "run", "--env-file=one.env", "--", "gh", "auth", "tokens")
    assert done.returncode == 0, done.stderr
    assert done.stdout == "GH_STARTED auth tokens\n" and machine.asked == []


@pytest.mark.parametrize(
    "content", [None, "not json", "{}", '{"permissions": {"deny": "Bash(gh auth token)"}}']
)
def test_session_without_a_readable_deny_list_runs_nothing(machine, content):
    """Bug: a removed or damaged rules file silently reopens the gap behind op run."""
    rules = machine.home / "task-123/.claude/access-settings.json"
    if content is None:
        rules.unlink()
    else:
        rules.write_text(content)
    done = op(machine, "run", "--env-file=one.env", "--", "sh", "-c", "echo CHILD_STARTED")
    assert done.returncode == 1 and done.stdout == "", done.stderr
    assert str(rules) in done.stderr and "Traceback" not in done.stderr
    assert real_calls(machine) == []
