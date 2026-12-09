"""The agent commands reach the board's fixed entry and remove a question only after its answer."""

import io
import json
from pathlib import Path
import subprocess
import sys
from types import SimpleNamespace

import pytest

from slopmeister.session import board, hosts, remote_ssh
from slopmeister.session.decision_board import cli
from slopmeister.session.decision_board import service as board_service
from tests.support.board import ORIGIN, QUESTION, RUN, place, rows

LISTED = {"questions": []}
ANSWERED = {
    "number": 4,
    "state": "answered",
    "answer": {"choice": 1, "option": "Hello", "note": ""},
}


@pytest.fixture
def mac(monkeypatch, tmp_path):
    """A workstation whose hosts file names another machine, every ssh call recorded, none run."""
    monkeypatch.setattr(board, "HOST_CONFIG", tmp_path / "absent.json")
    monkeypatch.setattr(Path, "home", classmethod(lambda cls: tmp_path))
    remote_ssh.config_path(tmp_path).parent.mkdir(mode=0o700)
    remote_ssh.config_path(tmp_path).write_text("Host agent-host\n  HostName 192.0.2.1\n")
    remote_ssh.config_path(tmp_path).chmod(0o600)
    place(tmp_path, "agent-host", "workstation")
    calls, replies = [], []

    def run(command, **options):
        calls.append((command, json.loads(options["input"]), options["timeout"]))
        return SimpleNamespace(returncode=0, stdout=json.dumps(replies.pop(0)).encode())

    monkeypatch.setattr(board.subprocess, "run", run)
    return SimpleNamespace(home=tmp_path, calls=calls, replies=replies)


def stdin(monkeypatch, value):
    monkeypatch.setattr(sys, "stdin", io.TextIOWrapper(io.BytesIO(json.dumps(value).encode())))


def test_mac_post_runs_the_fixed_entry_over_the_pinned_alias_with_the_question_on_stdin(
    mac, monkeypatch, capsys
):
    stdin(monkeypatch, QUESTION)
    mac.replies.extend([LISTED, {"number": 7, "url": "https://board.example.test:8445/"}])
    assert board.main(["post", "--run", RUN]) == 0
    assert json.loads(capsys.readouterr().out)["number"] == 7
    [(_, probe, _), (command, request, timeout)] = mac.calls
    assert probe == {"op": "list", "environment": "workstation", "run": RUN}
    entry = "'/usr/local/bin/decision-board' 'request'"
    assert command == remote_ssh.argv(mac.home, "agent-host", entry)
    assert request == {"op": "post", "environment": "workstation", "question": QUESTION, "run": RUN}
    assert timeout == board.COMMAND_SECONDS
    assert QUESTION["title"] not in " ".join(command) and RUN not in " ".join(command)


@pytest.mark.parametrize("given,environment", [([], "workstation"), (["--environment", "x"], "x")])
def test_mac_post_names_this_machine_unless_the_caller_does(
    mac, monkeypatch, capsys, given, environment
):
    """The answer notice must reach the machine that asked, docs/board.md."""
    stdin(monkeypatch, QUESTION)
    mac.replies.extend([LISTED, {"number": 7, "url": "https://board.example.test:8445/"}])
    assert board.main(["post", "--run", RUN, *given]) == 0
    capsys.readouterr()
    [_, (_, request, _)] = mac.calls
    assert request["environment"] == environment


@pytest.mark.parametrize("given,environment", [([], "workstation"), (["--environment", "x"], "x")])
def test_list_and_withdraw_name_the_asking_machine(mac, capsys, given, environment):
    """A bot of the same name on another machine must not list or withdraw this one's questions."""
    mac.replies.extend([{"questions": []}, {"removed": 4}])
    assert board.main(["list", "--run", RUN, *given]) == 0
    assert board.main(["withdraw", "--run", RUN, "--number", "4", "--board", "remote", *given]) == 0
    assert [request["environment"] for _, request, _ in mac.calls] == [environment] * 2


def test_mac_refuses_an_alias_the_ssh_route_does_not_declare(mac, monkeypatch, capsys):
    place(mac.home, "elsewhere", "workstation")
    assert board.main(["list", "--run", RUN]) == 1
    assert "SSH alias elsewhere is not declared" in capsys.readouterr().err
    assert mac.calls == []


def test_mac_reports_a_host_that_did_not_answer(mac, monkeypatch, capsys):
    failed = SimpleNamespace(returncode=255, stdout=b"")
    monkeypatch.setattr(board.subprocess, "run", lambda *args, **options: failed)
    assert board.main(["withdraw", "--board", "remote", "--run", RUN, "--number", "4"]) == 1
    assert "ssh did not reach the decision board's host" in capsys.readouterr().err


def test_mac_pickup_reads_the_answer_and_then_removes_the_question(mac, capsys):
    mac.replies.extend([ANSWERED, {"removed": 4}])
    assert board.main(["pickup", "--board", "remote", "--run", RUN, "--number", "4"]) == 0
    assert json.loads(capsys.readouterr().out) == ANSWERED
    assert [request for _, request, _ in mac.calls] == [
        {"op": "read", "number": 4, "environment": "workstation", "run": RUN},
        {"op": "remove", "number": 4, "environment": "workstation", "run": RUN},
    ]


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
    arguments = [
        "pickup",
        "--board",
        "remote",
        "--config",
        str(host.settings),
        "--run",
        RUN,
        "--number",
        "4",
    ]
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
    arguments = [
        "pickup",
        "--board",
        "remote",
        "--config",
        str(host.settings),
        "--run",
        RUN,
        "--number",
        "4",
    ]
    assert board.main(arguments) == 1
    assert json.loads(capsys.readouterr().out) == ANSWERED


def test_socket_post_names_no_orca_environment(host, monkeypatch, capsys):
    stdin(monkeypatch, QUESTION)
    host.replies.append({"number": 1, "url": "https://board.example.test:8445/"})
    assert board.main(["post", "--config", str(host.settings), "--run", RUN]) == 0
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


@pytest.mark.parametrize(
    "error, reply",
    [
        (ValueError("no question 9"), {"error": "no question 9"}),
        # The Mac reads unreachable as a board that stored nothing, so its post moves to local.
        (board_service.Unreachable("down"), {"error": "down", "unreachable": True}),
    ],
)
def test_fixed_entry_relays_one_request_and_reports_a_refusal_as_json(
    host, monkeypatch, capsys, error, reply
):
    def refuse(config, request):
        raise error

    monkeypatch.setattr(board_service, "call", refuse)
    stdin(monkeypatch, {"op": "read", "run": RUN, "number": 9})
    assert cli.main(["request", "--config", str(host.settings)]) == 0
    assert json.loads(capsys.readouterr().out) == reply


@pytest.mark.parametrize("command", ["serve", "notify"])
def test_service_refuses_to_start_with_incomplete_settings(host, capsys, command):
    assert cli.main([command, "--config", str(host.settings)]) == 1
    error = capsys.readouterr().err
    assert "board settings lack" in error and "operator" in error and "agent_user" in error


@pytest.fixture
def boards(host, monkeypatch, tmp_path):
    """A remote board on the host's socket and a local board, each up or down by the test."""
    monkeypatch.setenv("XDG_STATE_HOME", str(tmp_path / "state"))
    local_socket = board.local.settings({})["agent_socket"]
    up = {"remote": True, "local": True}

    def call(config, request):
        name = "local" if config["agent_socket"] == local_socket else "remote"
        host.calls.append((name, request["op"]))
        if not up[name]:
            raise board_service.Unreachable(f"the {name} socket is down")
        return {"number": 3} if request["op"] == "post" else ANSWERED

    monkeypatch.setattr(board_service, "call", call)
    return up


def run(host, monkeypatch, *arguments):
    stdin(monkeypatch, QUESTION)
    return board.main([*arguments, "--config", str(host.settings), "--run", RUN])


@pytest.mark.parametrize(
    "case", [(True, True, "remote"), (False, True, "local"), (False, False, None)]
)
def test_only_a_post_moves_to_the_local_board_when_the_remote_board_is_down(
    host, boards, monkeypatch, capsys, case
):
    remote, local, landed = case
    boards.update(remote=remote, local=local)
    code = run(host, monkeypatch, "post")
    output = capsys.readouterr()
    if landed:
        assert code == 0 and json.loads(output.out) == {"number": 3, "board": landed}
    else:
        assert code == 1 and "start one with task board:start" in output.err
    assert ("posting to the local board" in output.err) is (not remote)


def test_a_remote_refusal_never_moves_the_question(host, boards, monkeypatch, capsys):
    """A refusal means the remote board answered, so a local copy would be a second question."""

    def refuse(config, request):
        host.calls.append(("remote", request["op"]))
        raise ValueError("the board is full")

    monkeypatch.setattr(board_service, "call", refuse)
    assert run(host, monkeypatch, "post") == 1
    assert host.calls == [("remote", "post")] and "the board is full" in capsys.readouterr().err


@pytest.mark.parametrize("command", [["pickup", "--number", "4"], ["withdraw", "--number", "4"]])
def test_pickup_and_withdraw_use_only_the_board_that_issued_the_number(
    host, boards, monkeypatch, capsys, command
):
    """Each board issues its own numbers, so a number without its board can reach the wrong one."""
    with pytest.raises(SystemExit):
        run(host, monkeypatch, *command)
    assert "the following arguments are required: --board" in capsys.readouterr().err
    assert host.calls == []
    boards["remote"] = False
    assert run(host, monkeypatch, *command, "--board", "remote") == 1
    assert {name for name, _ in host.calls} == {"remote"}
    host.calls.clear()
    assert run(host, monkeypatch, *command, "--board", "local") == 0
    assert {name for name, _ in host.calls} == {"local"}


@pytest.mark.parametrize(
    "reply",
    [
        SimpleNamespace(returncode=255, stdout=b""),
        SimpleNamespace(returncode=0, stdout=b'{"error": "down", "unreachable": true}'),
    ],
)
def test_mac_post_moves_to_the_local_board_when_ssh_cannot_reach_the_remote_board(
    mac, monkeypatch, capsys, reply
):
    monkeypatch.setenv("XDG_STATE_HOME", str(mac.home / "state"))
    monkeypatch.setattr(board.subprocess, "run", lambda *args, **options: reply)
    monkeypatch.setattr(board_service, "call", lambda config, request: {"number": 3})
    stdin(monkeypatch, QUESTION)
    assert board.main(["post", "--run", RUN]) == 0
    assert json.loads(capsys.readouterr().out) == {"number": 3, "board": "local"}


@pytest.mark.parametrize("case", ["setting says local", "no remote board configured"])
def test_the_board_setting_routes_a_post_before_any_remote_board(mac, monkeypatch, capsys, case):
    if case == "setting says local":
        setting = mac.home / board.local.SETTING
        setting.parent.mkdir(parents=True, exist_ok=True)
        setting.write_text('{"mode": "local"}')
        setting.chmod(0o600)
    else:
        (mac.home / hosts.HOSTS).unlink()
    monkeypatch.setenv("XDG_STATE_HOME", str(mac.home / "state"))
    monkeypatch.setattr(board_service, "call", lambda config, request: {"number": 3})
    stdin(monkeypatch, QUESTION)
    assert board.main(["post", "--run", RUN]) == 0
    assert json.loads(capsys.readouterr().out) == {"number": 3, "board": "local"}
    assert mac.calls == []


@pytest.fixture
def dropping(mac, monkeypatch, tmp_path):
    """Real remote and local stores. Each ssh call follows the next step: reach the remote board,
    drop the session after the board handled the request, or reach no host at all."""
    monkeypatch.setenv("XDG_STATE_HOME", str(tmp_path / "state"))
    stores = {"remote": tmp_path / "remote.sqlite", "local": tmp_path / "local.sqlite"}
    steps = []

    def ssh(command, **options):
        step = steps.pop(0)
        if step != "down":
            settings = {"store": str(stores["remote"]), "origin": ORIGIN}
            reply = board_service.reply_to(settings, options["input"] + b"\n")
        if step == "timeout":
            raise subprocess.TimeoutExpired(command, board.COMMAND_SECONDS)
        if step != "ok":
            return SimpleNamespace(returncode=board.SSH_FAILED, stdout=b"")
        return SimpleNamespace(returncode=0, stdout=json.dumps(reply).encode())

    def local(config, request):
        settings = {"store": str(stores["local"]), "origin": ORIGIN}
        return board_service.reply_to(settings, json.dumps(request).encode() + b"\n")

    monkeypatch.setattr(board.subprocess, "run", ssh)
    monkeypatch.setattr(board_service, "call", local)
    return SimpleNamespace(stores=stores, steps=steps)


def post(monkeypatch, capsys, *flags):
    stdin(monkeypatch, QUESTION)
    code = board.main(["post", "--run", RUN, *flags])
    return code, capsys.readouterr()


@pytest.mark.parametrize("loss", ["drop", "timeout"])
def test_dropped_ssh_session_after_a_stored_post_leaves_one_question(
    dropping, monkeypatch, capsys, loss
):
    dropping.steps.extend(["ok", loss, "ok"])
    code, output = post(monkeypatch, capsys)
    [stored] = rows(dropping.stores["remote"])
    assert code == 0 and json.loads(output.out)["number"] == stored["number"]
    assert json.loads(output.out)["board"] == "remote" and "attempt 1 of 2" in output.err
    assert not dropping.stores["local"].exists() or rows(dropping.stores["local"]) == []


def test_a_post_that_drops_twice_never_moves_and_its_rerun_returns_the_number(
    dropping, monkeypatch, capsys
):
    dropping.steps.extend(["ok", "drop", "drop"])
    code, output = post(monkeypatch, capsys)
    assert code == 1 and "--board remote" in output.err
    [stored] = rows(dropping.stores["remote"])
    dropping.steps.append("down")
    code, output = post(monkeypatch, capsys, "--board", "remote")
    assert code == 1 and "posting to the local board" not in output.err
    dropping.steps.append("ok")
    code, output = post(monkeypatch, capsys, "--board", "remote")
    assert code == 0 and json.loads(output.out)["number"] == stored["number"]
    assert len(rows(dropping.stores["remote"])) == 1
    assert not dropping.stores["local"].exists()
