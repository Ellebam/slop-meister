"""The agent commands reach the board's fixed entry and remove a question only after its answer."""

import io
import json
from pathlib import Path
import socket
import subprocess
import sys
from types import SimpleNamespace

import pytest

from slopmeister.session import board, board_service, hosts, remote_ssh
from tests.support.board import QUESTION, RUN

ANSWERED = {
    "number": 4,
    "state": "answered",
    "answer": {"choice": 1, "option": "Hello", "note": ""},
}


@pytest.fixture
def away(monkeypatch, tmp_path):
    """A workstation whose hosts file names another machine, every ssh call recorded, none run."""
    monkeypatch.setattr(Path, "home", classmethod(lambda cls: tmp_path))
    remote_ssh.config_path(tmp_path).parent.mkdir(mode=0o700)
    remote_ssh.config_path(tmp_path).write_text("Host agent-host\n  HostName 192.0.2.1\n")
    remote_ssh.config_path(tmp_path).chmod(0o600)
    place(tmp_path, "agent-host", "workstation")
    calls, replies, sent = [], [], []

    def run(command, **options):
        sent.append(options["input"])
        calls.append((command, json.loads(options["input"]), options["timeout"]))
        return SimpleNamespace(returncode=0, stdout=json.dumps(replies.pop(0)).encode())

    monkeypatch.setattr(board.subprocess, "run", run)
    return SimpleNamespace(home=tmp_path, calls=calls, replies=replies, sent=sent)


def place(home, board_host, own):
    """The hosts file with the board's machine, and this machine's own alias."""
    inventory = {"all": {"children": {"board": {"hosts": {board_host: {}}}}}}
    path = home / hosts.HOSTS
    path.parent.mkdir(parents=True, exist_ok=True)
    path.parent.chmod(0o700)
    path.parent.parent.chmod(0o700)
    path.write_text(json.dumps(inventory))
    path.chmod(0o600)
    (home / hosts.HOST_ALIAS).write_text(own + "\n")
    (home / hosts.HOST_ALIAS).chmod(0o600)


def stdin(monkeypatch, value):
    monkeypatch.setattr(sys, "stdin", io.TextIOWrapper(io.BytesIO(json.dumps(value).encode())))


def test_post_from_another_machine_runs_the_fixed_entry_over_the_pinned_alias(
    away, monkeypatch, capsys
):
    stdin(monkeypatch, QUESTION)
    away.replies.append({"number": 7, "url": "https://board.example.test:8445/"})
    assert board.main(["post", "--run", RUN]) == 0
    assert json.loads(capsys.readouterr().out)["number"] == 7
    [(command, request, timeout)] = away.calls
    entry = "'/usr/local/bin/decision-board' 'request'"
    assert command == remote_ssh.argv(away.home, "agent-host", entry)
    # The answer notice must reach the machine that asked, so the post names its alias.
    assert request == {"op": "post", "environment": "workstation", "question": QUESTION, "run": RUN}
    assert timeout == board.COMMAND_SECONDS
    assert QUESTION["title"] not in " ".join(command) and RUN not in " ".join(command)


def test_question_in_another_script_reaches_the_remote_board_as_utf8(away, monkeypatch, capsys):
    """Bug: ASCII escapes tripled a question in Chinese past the byte limit its text keeps."""
    question = json.dumps(QUESTION | {"context": "決" * 3000}, ensure_ascii=False).encode()
    monkeypatch.setattr(sys, "stdin", io.TextIOWrapper(io.BytesIO(question)))
    away.replies.append({"number": 7, "url": "https://board.example.test:8445/"})
    assert board.main(["post", "--run", RUN]) == 0
    capsys.readouterr()
    assert "決".encode() in away.sent[0] and len(away.sent[0]) < board_service.MAX_REQUEST


def test_post_names_the_orca_environment_the_caller_gives(away, monkeypatch, capsys):
    stdin(monkeypatch, QUESTION)
    away.replies.append({"number": 7, "url": "https://board.example.test:8445/"})
    assert board.main(["post", "--run", RUN, "--environment", "laptop"]) == 0
    capsys.readouterr()
    [(_, request, _)] = away.calls
    assert request["environment"] == "laptop"


def test_board_host_the_ssh_route_does_not_declare_is_refused(away, capsys):
    place(away.home, "elsewhere", "workstation")
    assert board.main(["list", "--run", RUN]) == 1
    assert "SSH alias elsewhere is not declared" in capsys.readouterr().err
    assert away.calls == []


def test_board_host_that_did_not_answer_is_reported(away, monkeypatch, capsys):
    failed = SimpleNamespace(returncode=255, stdout=b"")
    monkeypatch.setattr(board.subprocess, "run", lambda *args, **options: failed)
    assert board.main(["withdraw", "--run", RUN, "--number", "4"]) == 1
    assert "did not answer" in capsys.readouterr().err


def test_pickup_from_another_machine_reads_the_answer_and_then_removes_the_question(away, capsys):
    away.replies.extend([ANSWERED, {"removed": 4}])
    assert board.main(["pickup", "--run", RUN, "--number", "4"]) == 0
    assert json.loads(capsys.readouterr().out) == ANSWERED
    mine = {"number": 4, "run": RUN, "environment": "workstation"}
    assert [request for _, request, _ in away.calls] == [
        {"op": "read"} | mine,
        {"op": "remove"} | mine,
    ]


@pytest.mark.parametrize("given,environment", [([], "workstation"), (["--environment", "x"], "x")])
def test_list_and_withdraw_name_the_asking_machine(away, capsys, given, environment):
    """Bug: a bot of the same name on another machine listed and withdrew this one's questions."""
    away.replies.extend([{"questions": []}, {"removed": 4}])
    assert board.main(["list", "--run", RUN, *given]) == 0
    assert board.main(["withdraw", "--run", RUN, "--number", "4", *given]) == 0
    assert [request["environment"] for _, request, _ in away.calls] == [environment] * 2


def test_no_test_can_reach_a_live_board_through_the_fallback_settings(tmp_path_factory):
    """Bug: a mutated route fell back to the host's settings and posted to the live board."""
    assert board.HOST_CONFIG.is_relative_to(tmp_path_factory.getbasetemp())
    assert not board.HOST_CONFIG.exists()
    live = "/run/decision-board/absent.sock"
    with pytest.raises(PermissionError, match="live decision board"):
        socket.socket(socket.AF_UNIX).connect(live)
    # A client in a fresh interpreter keeps the host's fallback, so its connect must fail as well.
    reach = f"import socket; socket.socket(socket.AF_UNIX).connect({live!r})"
    child = subprocess.run([sys.executable, "-c", reach], capture_output=True, text=True)
    assert "must not reach the live decision board" in child.stderr


@pytest.mark.parametrize("config", [None, 0o700, 0o775], ids=["no-folder", "private", "group"])
def test_machine_without_a_hosts_file_says_in_one_line_that_no_board_is_set_up(
    monkeypatch, tmp_path, capsys, config
):
    """Bug: a group-writable ~/.config without a hosts file reported an unsafe hosts file."""
    monkeypatch.setattr(Path, "home", classmethod(lambda cls: tmp_path))
    if config is not None:
        (tmp_path / ".config").mkdir()
        (tmp_path / ".config").chmod(config)
    stdin(monkeypatch, QUESTION)
    assert board.main(["post", "--run", RUN]) == 1
    output = capsys.readouterr()
    assert output.out == ""
    assert output.err == "board: no decision board is set up on this machine\n"


def test_hosts_file_behind_a_folder_that_cannot_be_searched_is_an_error(away, capsys):
    """Bug: a hosts file the client could not look up was reported as no board."""
    folder = (away.home / hosts.HOSTS).parent
    folder.chmod(0o600)
    try:
        assert board.main(["list", "--run", RUN]) == 1
    finally:
        folder.chmod(0o700)
    error = capsys.readouterr().err
    assert error.startswith("board: ") and "no decision board" not in error
    assert "Permission denied" in error


def test_machine_that_does_not_know_its_own_alias_asks_no_board(away, capsys):
    """Without its alias a machine cannot tell its own board from one on another machine."""
    (away.home / hosts.HOST_ALIAS).unlink()
    assert board.main(["list", "--run", RUN]) == 1
    assert "machine alias" in capsys.readouterr().err and away.calls == []


@pytest.fixture
def host(monkeypatch, tmp_path):
    """The board's host with protected settings, every agent socket call recorded."""
    settings = tmp_path / "decision-board.json"
    settings.write_text(json.dumps({"agent_socket": str(tmp_path / "agent.sock")}))
    settings.chmod(0o644)
    calls, replies = [], []

    def call(config, request):
        calls.append(request)
        return replies.pop(0)

    monkeypatch.setattr(board_service, "call", call)
    return SimpleNamespace(settings=settings, calls=calls, replies=replies)


def test_pickup_of_an_open_question_keeps_it_on_the_board(host, capsys):
    host.replies.append(ANSWERED | {"state": "open", "answer": None})
    arguments = ["pickup", "--config", str(host.settings), "--run", RUN, "--number", "4"]
    assert board.main(arguments) == 1
    output = capsys.readouterr()
    assert "question 4 has no answer yet" in output.err and output.out == ""
    assert [request["op"] for request in host.calls] == ["read"]


def test_pickup_has_printed_the_answer_when_its_removal_fails(host, monkeypatch, capsys):
    """Removal before the print loses the answer when the removal's reply is lost on the way."""

    def call(config, request):
        if request["op"] == "remove":
            raise OSError("reply lost")
        return ANSWERED

    monkeypatch.setattr(board_service, "call", call)
    arguments = ["pickup", "--config", str(host.settings), "--run", RUN, "--number", "4"]
    assert board.main(arguments) == 1
    assert json.loads(capsys.readouterr().out) == ANSWERED


def test_local_post_names_no_orca_environment(host, monkeypatch, capsys):
    stdin(monkeypatch, QUESTION)
    host.replies.append({"number": 1, "url": "https://board.example.test:8445/"})
    assert board.main(["post", "--config", str(host.settings), "--run", RUN]) == 0
    assert host.calls == [{"op": "post", "environment": "", "question": QUESTION, "run": RUN}]


def test_machine_the_hosts_file_names_for_the_board_uses_its_own_socket(
    host, monkeypatch, tmp_path, capsys
):
    """One machine runs everything, and two Linux machines must not both look for a local board."""
    monkeypatch.setattr(Path, "home", classmethod(lambda cls: tmp_path))
    monkeypatch.setattr(board, "HOST_CONFIG", host.settings)
    monkeypatch.setattr(board.subprocess, "run", lambda *a, **k: pytest.fail("ran ssh"))
    place(tmp_path, "agent-host", "agent-host")
    stdin(monkeypatch, QUESTION)
    host.replies.append({"number": 1, "url": "https://board.example.test:8445/"})
    assert board.main(["post", "--run", RUN]) == 0
    assert host.calls == [{"op": "post", "environment": "", "question": QUESTION, "run": RUN}]


DAMAGE = ["group-writable", "foreign-owner", "link", "list", "oversized", "number"]


@pytest.mark.parametrize("damage", DAMAGE)
def test_settings_another_account_could_have_written_are_refused(
    host, tmp_path, capsys, monkeypatch, damage
):
    if damage == "group-writable":
        host.settings.chmod(0o664)
    elif damage == "foreign-owner":
        owner = host.settings.stat().st_uid
        monkeypatch.setattr(board.os, "getuid", lambda: owner + 1)
    elif damage == "link":
        real = host.settings.rename(tmp_path / "real.json")
        host.settings.symlink_to(real)
    else:
        text = {"list": "[]", "number": '{"agent_socket": 1}'}.get(damage, " " * 5000 + "{}")
        host.settings.write_text(text)
    assert board.main(["list", "--config", str(host.settings), "--run", RUN]) == 1
    assert "board:" in capsys.readouterr().err and host.calls == []


def test_fixed_entry_relays_one_request_and_reports_a_refusal_as_json(host, monkeypatch, capsys):
    def refuse(config, request):
        raise ValueError("no question 9 for this Run")

    monkeypatch.setattr(board_service, "call", refuse)
    stdin(monkeypatch, {"op": "read", "run": RUN, "number": 9})
    assert board.main(["request", "--config", str(host.settings)]) == 0
    assert json.loads(capsys.readouterr().out) == {"error": "no question 9 for this Run"}


@pytest.mark.parametrize("command", ["serve", "notify"])
def test_service_refuses_to_start_with_incomplete_settings(host, capsys, command):
    assert board.main([command, "--config", str(host.settings)]) == 1
    error = capsys.readouterr().err
    assert "board settings lack" in error and "operator" in error and "agent_user" in error


@pytest.mark.parametrize("entry", [hosts.HOSTS, hosts.HOST_ALIAS])
def test_folder_another_account_can_write_never_routes_the_board(away, monkeypatch, entry):
    """Bug: a group member could replace a private hosts or alias file through its folder."""
    shared = away.home / "shared"
    shared.mkdir(mode=0o700)
    (away.home / entry).rename(shared / "file")
    (away.home / entry).symlink_to(shared / "file")
    shared.chmod(0o770)
    stdin(monkeypatch, QUESTION)
    assert board.main(["post", "--run", RUN]) == 1
    assert away.calls == []


def test_one_socket_for_the_page_and_the_agent_never_starts(tmp_path, monkeypatch, capsys):
    """Bug: the agent listener replaced the page's socket, so the board ran without its page."""
    config = tmp_path / "board.json"
    values = {key: "x" for key in board.SERVICE_KEYS} | {"agent_user": "agent"}
    socket_path = str(tmp_path / "board.sock")
    values |= {"web_socket": socket_path, "agent_socket": str(tmp_path / "." / "board.sock")}
    config.write_text(json.dumps(values))
    config.chmod(0o600)
    monkeypatch.setattr(board_service, "serve", lambda settings: pytest.fail("the board started"))
    assert board.main(["serve", "--config", str(config)]) == 1
    assert "one socket" in capsys.readouterr().err


def test_unused_alias_another_account_can_write_still_says_no_board(away, monkeypatch, capsys):
    """Bug: a private hosts file without a board group failed on the alias it never uses."""
    (away.home / hosts.HOSTS).write_text(json.dumps({"all": {"children": {"other": {}}}}))
    (away.home / hosts.HOST_ALIAS).chmod(0o664)
    stdin(monkeypatch, QUESTION)
    assert board.main(["post", "--run", RUN]) == 1
    assert capsys.readouterr().err == "board: no decision board is set up on this machine\n"
