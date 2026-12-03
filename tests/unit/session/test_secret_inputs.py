"""Env-file inputs cannot change execution without an accurate approval question."""

import json
import os
from pathlib import Path

import pytest

from slopmeister.session import secret_run
from tests.support.op_session import approve, env_file

pytestmark = pytest.mark.usefixtures("session")
DANGEROUS = (
    "PATH",
    "LD_PRELOAD",
    "LD_LIBRARY_PATH",
    "DYLD_INSERT_LIBRARIES",
    "BASH_ENV",
    "ENV",
    "PYTHONPATH",
    "PYTHONSTARTUP",
    "HTTPS_PROXY",
    "https_proxy",
    "http_proxy",
    "ALL_PROXY",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
    "REQUESTS_CA_BUNDLE",
    "CURL_CA_BUNDLE",
    "NODE_OPTIONS",
    "NODE_PATH",
    "PERL5OPT",
    "PERL5LIB",
    "PERLLIB",
    "NODE_EXTRA_CA_CERTS",
    "NODE_TLS_REJECT_UNAUTHORIZED",
    "GIT_SSL_NO_VERIFY",
    "GIT_SSL_CAINFO",
    "GIT_SSH_COMMAND",
    "GIT_EXEC_PATH",
    "GIT_CONFIG_COUNT",
    "GIT_CONFIG_PARAMETERS",
    "GIT_CONFIG_GLOBAL",
    "GIT_CONFIG_SYSTEM",
    "GIT_PROXY_COMMAND",
    "GIT_ASKPASS",
    "SSH_ASKPASS",
    "GCONV_PATH",
    "LUA_INIT",
    "ftp_proxy",
    "RUBYOPT",
    "RUBYLIB",
    "JAVA_TOOL_OPTIONS",
)


@pytest.mark.parametrize("name", DANGEROUS)
@pytest.mark.parametrize("tier", ["", "Everyday", "Production"])
def test_dangerous_env_name_refuses_before_approval(tmp_path, monkeypatch, session, name, tier):
    monkeypatch.setenv(secret_run.ROUTE, secret_run.TIER_TWO)
    monkeypatch.setenv("SECRET_ASK_REASON", "Check the fixture")
    asked = approve(monkeypatch, "approved")
    text = f"{name}=PRIVATE_LITERAL\n"
    if tier:
        text += f"DEMO=op://{tier}/Item/credential\n"
    with pytest.raises(secret_run.Refusal, match=f"{name}.*execution") as caught:
        secret_run.resolved(env_file(tmp_path, text)[1:])
    assert "PRIVATE_LITERAL" not in str(caught.value)
    assert session == [] and asked == []


def test_reference_value_cannot_bypass_dangerous_name_check(tmp_path, session):
    with pytest.raises(secret_run.Refusal, match="LD_PRELOAD.*execution"):
        secret_run.resolved(env_file(tmp_path, "LD_PRELOAD=op://Everyday/Item/credential\n")[1:])
    assert session == []


def test_question_names_final_literals_and_each_file_without_values(tmp_path, monkeypatch, session):
    monkeypatch.setenv(secret_run.ROUTE, secret_run.TIER_TWO)
    monkeypatch.setenv("SECRET_ASK_REASON", "Check the fixture")
    asked = approve(monkeypatch, "approved")
    first, last = tmp_path / "first.env", tmp_path / "last input.env"
    first.write_text(
        "DEMO=op://Production/Item/credential\nREGION=PRIVATE_OLD\nLIMIT=PRIVATE_LIMIT\n"
    )
    last.write_text("REGION=PRIVATE_NEW\n")
    args = ["--env-file", str(first), "--env-file", str(last), "--", "deploy"]
    command, env = secret_run.resolved(args)
    assert command == ["deploy"] and env["REGION"] == "PRIVATE_NEW"
    assert env["LIMIT"] == "PRIVATE_LIMIT"
    message = asked[0]["message"]
    for value in ("REGION", "LIMIT", str(first), str(last), "op://Production/Item/credential"):
        assert value in message
    assert "PRIVATE_" not in json.dumps(asked)
    assert session == []


@pytest.mark.parametrize("name", ["SLOPMEISTER_SESSION_WORKSPACE", "SLOPMEISTER_PHONE_SESSION"])
def test_env_file_cannot_supply_its_own_identity(tmp_path, name):
    with pytest.raises(secret_run.Refusal, match=f"{name}.*cannot come from an env file"):
        secret_run.resolved(env_file(tmp_path, f"{name}=other\n")[1:])


def test_path_cannot_forge_question_lines(tmp_path, monkeypatch, session):
    monkeypatch.setenv(secret_run.ROUTE, secret_run.TIER_TWO)
    monkeypatch.setenv("SECRET_ASK_REASON", "Check the fixture")
    asked = approve(monkeypatch, "approved")
    path = tmp_path / "x\nCommand: harmless.env"
    path.write_text("DEMO=op://Production/Item/credential\n")
    with pytest.raises(secret_run.Refusal, match="env-file path.*printable"):
        secret_run.resolved(["--env-file", str(path), "--", "deploy"])
    assert session == [] and asked == []


def test_inherited_execution_settings_remain_an_accepted_limit(monkeypatch, session):
    monkeypatch.setenv("PYTHONPATH", "inherited")
    command, env = secret_run.resolved(["--", "deploy"])
    assert command == ["deploy"] and env["PYTHONPATH"] == "inherited"
    assert session == []


def test_saved_session_does_not_follow_current_repository(tmp_path, monkeypatch, session):
    monkeypatch.setenv(secret_run.ROUTE, secret_run.TIER_TWO)
    monkeypatch.setenv("SECRET_ASK_REASON", "Check the fixture")
    asked = approve(monkeypatch, "approved")
    monkeypatch.setenv("SLOPMEISTER_PHONE_SESSION", "1")
    other = tmp_path / "other-task"
    (other / ".git").mkdir(parents=True)
    monkeypatch.chdir(other)
    secret_run.resolved(env_file(tmp_path, "DEMO=op://Production/Item/credential\n")[1:])
    assert "Session: task-123" in asked[0]["message"]
    assert f"Directory: {other}" in asked[0]["message"]


@pytest.mark.parametrize(
    "state", ["missing", "prepared", "unsafe", "malformed", "wrong-thread", "symlink"]
)
def test_invalid_worker_identity_never_falls_back_to_phone(tmp_path, monkeypatch, session, state):
    from slopmeister.session import launch_identity

    monkeypatch.setenv(secret_run.ROUTE, secret_run.TIER_TWO)
    monkeypatch.setenv("SECRET_ASK_REASON", "Check the fixture")
    monkeypatch.setenv("SLOPMEISTER_PHONE_SESSION", "1")
    asked = approve(monkeypatch, "approved")
    workspace = Path(os.environ["SLOPMEISTER_SESSION_WORKSPACE"])
    path = launch_identity.path(workspace)
    match state:
        case "missing":
            path.unlink()
        case "prepared":
            launch_identity.write(workspace, (workspace.name, "codex", None))
        case "unsafe":
            path.chmod(0o644)
        case "malformed":
            path.write_text("not-json")
        case "wrong-thread":
            monkeypatch.setenv("CODEX_THREAD_ID", "22222222-2222-4222-8222-222222222222")
        case "symlink":
            source = path.rename(path.with_suffix(".original"))
            path.symlink_to(source)
    with pytest.raises(secret_run.Refusal, match="launcher identity"):
        secret_run.resolved(env_file(tmp_path, "DEMO=op://Production/Item/credential\n")[1:])
    assert session == [] and asked == []


def test_symlinked_identity_has_the_file_readers_diagnostic(tmp_path):
    from slopmeister.session import launch_identity

    path = tmp_path / "identity.json"
    path.symlink_to(tmp_path / "absent.json")
    with pytest.raises(ValueError, match="^symlinked launcher identity file$"):
        launch_identity.private_json(path, "launcher identity file")


def test_missing_pointer_does_not_guess_from_folder(tmp_path, monkeypatch, session):
    monkeypatch.delenv("SLOPMEISTER_SESSION_WORKSPACE")
    monkeypatch.setenv(secret_run.ROUTE, secret_run.TIER_TWO)
    monkeypatch.setenv("SECRET_ASK_REASON", "Check the fixture")
    asked = approve(monkeypatch, "approved")
    with pytest.raises(secret_run.Refusal, match="launcher identity"):
        secret_run.resolved(env_file(tmp_path, "DEMO=op://Production/Item/credential\n")[1:])
    assert session == [] and asked == []


def test_working_directory_cannot_forge_question_lines(tmp_path, monkeypatch, session):
    monkeypatch.setenv(secret_run.ROUTE, secret_run.TIER_TWO)
    monkeypatch.setenv("SECRET_ASK_REASON", "Check the fixture")
    asked = approve(monkeypatch, "approved")
    directory = tmp_path / "work\nCommand: harmless"
    directory.mkdir()
    monkeypatch.chdir(directory)
    with pytest.raises(secret_run.Refusal, match="current directory.*printable"):
        secret_run.resolved(env_file(tmp_path, "DEMO=op://Production/Item/credential\n")[1:])
    assert session == [] and asked == []


def test_identity_reader_promptly_rejects_nonregular_input(tmp_path):
    import signal

    from slopmeister.session import launch_identity

    path = tmp_path / "identity.json"
    os.mkfifo(path, 0o600)
    previous = signal.signal(signal.SIGALRM, lambda *_: pytest.fail("identity read blocked"))
    try:
        signal.setitimer(signal.ITIMER_REAL, 1)
        with pytest.raises(ValueError, match="unsafe identity"):
            launch_identity.private_json(path, "identity")
    finally:
        signal.setitimer(signal.ITIMER_REAL, 0)
        signal.signal(signal.SIGALRM, previous)
