"""The installed op as a session runs it, with a stand-in real op and a stand-in Home Assistant."""

import json
import os
from pathlib import Path
import secrets
import shlex
import sys

import pytest

from slopmeister.session import secret_approval, secret_tier
from tests.support.fakes import fake_binary
from tests.support.installed_op import PIPE, REAL_OP, op, real_calls
from tests.support.op_session import ONE, TWO, private

CHILD = ["sh", "-c", 'echo "CHILD token=${OP_SERVICE_ACCOUNT_TOKEN:-absent} demo=$DEMO"']


def test_tier_one_reaches_the_command_without_a_question_or_the_token(machine):
    """Bug: an everyday secret asks the phone, or the command can read the service token."""
    done = op(machine, "run", "--env-file=one.env", "--", *CHILD)
    assert done.returncode == 0, done.stderr
    assert done.stdout == "CHILD token=absent demo=op://Everyday/Item/credential\n"
    (call,) = real_calls(machine)
    assert call.startswith("run -- /usr/bin/env -u OP_SERVICE_ACCOUNT_TOKEN ")
    assert call.endswith(f"token={ONE}")
    assert machine.asked == []


def test_browser_credentials_share_one_approval_without_exposing_values(machine, tmp_path):
    references = {
        "BROWSER_LOGIN_USERNAME": "op://Production/Login/username",
        "BROWSER_LOGIN_PASSWORD": "op://Production/Login/password",
        "BROWSER_LOGIN_OTP": "op://Production/Login/one-time password?attribute=otp",
    }
    resolved = {
        "BROWSER_LOGIN_USERNAME": "dummy-browser-user",
        "BROWSER_LOGIN_PASSWORD": "dummy-browser-password",
        "BROWSER_LOGIN_OTP": f"{secrets.randbelow(100_000_000):08d}",
    }
    env_file = "".join(f'{name}="{reference}"\n' for name, reference in references.items())
    private(machine.home / "login.env", env_file)
    resolver = "".join(
        f'test "${name}" = {shlex.quote(reference)} || exit 91\nexport {name}="$EXPECTED_{name}"\n'
        for name, reference in references.items()
    )
    fake_binary(tmp_path / "real", "op", resolver + REAL_OP)
    machine.extra_env.update({f"EXPECTED_{name}": value for name, value in resolved.items()})
    root = str(Path(__file__).resolve().parents[3])
    consumer = (
        f"import sys; sys.path.insert(0, {root!r}); import os; "
        "from slopmeister.session.browser_login import fields; "
        f"names = {list(references)!r}; "
        "assert all(fields([['#field', name]]) == [['#field', os.environ['EXPECTED_' + name]]] "
        "for name in names); print('BROWSER_CREDENTIALS_RECEIVED')"
    )
    done = op(
        machine,
        "tier-two",
        "--reason",
        "Log into the test service",
        "--",
        "op",
        "run",
        "--env-file=login.env",
        "--",
        sys.executable,
        "-c",
        consumer,
    )
    output = done.stdout + done.stderr + "\n".join(real_calls(machine)) + json.dumps(machine.asked)
    assert all(value not in output for value in resolved.values()), "credential reached output"
    assert done.returncode == 0 and done.stdout == "BROWSER_CREDENTIALS_RECEIVED\n", done.stderr
    (call,) = real_calls(machine)
    assert call.endswith(f"token={TWO}")
    (asked,) = machine.asked
    assert f"request {asked['id']} waits for Home Assistant approval" in done.stderr
    disclosed = next(
        line for line in asked["message"].splitlines() if line.startswith("References:")
    )
    assert disclosed == "References: " + ", ".join(f"{k}={v}" for k, v in references.items())
    assert (machine.home / "login.env").read_text() == env_file


@pytest.mark.parametrize("status", [0, 23])
def test_tier_two_needs_the_word_and_then_the_approval(machine, tmp_path, status):
    """Bug: a production secret resolves without the operator's word, or without the phone."""
    plain = op(machine, "run", "--env-file=two.env", "--", *CHILD)
    assert (
        plain.returncode == 1 and 'op tier-two --reason "<one line>" -- <command>' in plain.stderr
    )
    assert real_calls(machine) == [] and machine.asked == []
    payload = "-synthetic ' % $name\nlast\n"
    fake_binary(tmp_path / "real", "op", f"export DEMO={shlex.quote(payload)}\n" + REAL_OP)
    receiver = (
        f"import sys; assert sys.stdin.buffer.read() == {payload.encode()!r}; "
        f'print("REMOTE_RECEIVED"); sys.exit({status})'
    )
    fake_binary(
        tmp_path / "bin",
        "ssh",
        'test "${DEMO-unset}:${OP_SERVICE_ACCOUNT_TOKEN-unset}" = unset:unset || exit 90\n'
        'test "$*" = "-T -o BatchMode=yes remote-host consume-secret --stdin" || exit 91\n'
        f'exec env -i "{sys.executable}" -c {shlex.quote(receiver)}',
    )
    child = ["sh", "-c", PIPE, "sh", "remote-host", "consume-secret --stdin"]
    done = op(machine, "tier-two", "--", "op", "run", "--env-file=two.env", "--", *child)
    assert done.returncode == status and done.stdout == "REMOTE_RECEIVED\n", done.stderr
    (call,) = real_calls(machine)
    assert call.endswith(f"token={TWO}")
    (asked,) = machine.asked
    assert "References: DEMO=op://Production/Item/credential" in asked["message"]
    assert f"request {asked['id']} waits for Home Assistant approval" in done.stderr
    assert payload not in asked["message"] + done.stdout + done.stderr


def test_route_word_inside_an_op_run_is_refused(machine):
    """Bug: op run -- op tier-two passes the tools' allow rule and still counts as the word."""
    done = op(
        machine,
        "run",
        "--",
        "op",
        "tier-two",
        "--",
        "op",
        "run",
        "--env-file=two.env",
        "--",
        *CHILD,
    )
    assert done.returncode == 1 and "must be the outermost command" in done.stderr
    assert real_calls(machine) == [] and machine.asked == []


def test_desktop_route_uses_no_token_and_no_home_assistant(machine):
    """Bug: the ordered desktop route still depends on a token file or on Home Assistant."""
    for name in ("tier-one.token", "tier-two.token", secret_tier.LISTS, secret_approval.SETTINGS):
        (machine.home / secret_tier.DIRECTORY / name).unlink()
    done = op(machine, "desktop", "--", "op", "run", "--env-file=two.env", "--", *CHILD)
    assert done.returncode == 0, done.stderr
    (call,) = real_calls(machine)
    assert call.startswith("run --env-file=two.env -- /usr/bin/env -u OP_SERVICE_ACCOUNT_TOKEN ")
    assert call.endswith(f"{' '.join(CHILD)} token=none")
    assert machine.asked == []


def test_token_file_others_can_read_is_refused(machine):
    """Bug: a token file with loose permissions is used as if it were private."""
    os.chmod(machine.home / secret_tier.DIRECTORY / "tier-one.token", 0o644)
    done = op(machine, "run", "--env-file=one.env", "--", *CHILD)
    assert (
        done.returncode == 1 and "must be a regular file of this user with mode 600" in done.stderr
    )
    assert real_calls(machine) == []


@pytest.mark.parametrize("verdict", ["approved", "denied"])
def test_phone_session_keeps_secret_approval_without_a_worker(machine, verdict):
    machine.extra_env = {"SLOPMEISTER_PHONE_SESSION": "1"}
    machine.verdict = verdict
    done = op(machine, "tier-two", "--", "op", "run", "--env-file=two.env", "--", *CHILD)
    assert done.returncode == (0 if verdict == "approved" else 1), done.stderr
    assert "Session: Phone session" in machine.asked[0]["message"]
    assert bool(real_calls(machine)) == (verdict == "approved")
    assert bool(done.stdout) == (verdict == "approved")


def test_installed_wrapper_discloses_inputs_without_literal_values(machine):
    path = machine.home / "two.env"
    path.write_text(path.read_text() + "REGION=PRIVATE_LITERAL\n")
    done = op(machine, "tier-two", "--", "op", "run", "--env-file=two.env", "--", *CHILD)
    assert done.returncode == 0, done.stderr
    message = machine.asked[0]["message"]
    assert "Session: task-123" in message and "REGION" in message and "two.env" in message
    assert "PRIVATE_LITERAL" not in message


@pytest.mark.parametrize("marked", ["0", "1"])
@pytest.mark.parametrize("workspace", [None, "/foreign/task-123"])
def test_unavailable_launcher_identity_names_the_supported_pipe(machine, workspace, marked):
    machine.extra_env = {"SLOPMEISTER_SECRET_BROKER": marked}
    if workspace:
        machine.extra_env["SLOPMEISTER_SESSION_WORKSPACE"] = workspace
    done = op(machine, "tier-two", "--", "op", "run", "--env-file=two.env", "--", *CHILD)
    assert done.returncode == 1 and "launcher identity" in done.stderr
    assert "SSH standard input" in done.stderr
    assert "docs/1password-access.md#remote-commands" in done.stderr
    assert done.stdout == "" and real_calls(machine) == [] and machine.asked == []
