"""The hosts file names the remote board's machine, and only private files may route a question."""

import io
import json
from pathlib import Path
import sys
from types import SimpleNamespace

import pytest

from slopmeister.session import board, hosts, remote_ssh
from slopmeister.session.decision_board import service as board_service
from tests.support.board import QUESTION, RUN, place


@pytest.fixture
def away(monkeypatch, tmp_path):
    """A workstation whose hosts file names another machine. Every ssh and socket call is
    recorded, and a socket call is the local board taking the question."""
    monkeypatch.setattr(Path, "home", classmethod(lambda cls: tmp_path))
    monkeypatch.setenv("XDG_STATE_HOME", str(tmp_path / "state"))
    # A group of this account alone would count as private, so these folders name no such group.
    monkeypatch.setattr(remote_ssh, "_private_group", lambda gid: False)
    remote_ssh.config_path(tmp_path).parent.mkdir(mode=0o700)
    remote_ssh.config_path(tmp_path).write_text("Host agent-host\n  HostName 192.0.2.1\n")
    remote_ssh.config_path(tmp_path).chmod(0o600)
    place(tmp_path, "agent-host", "workstation")
    ssh, local = [], []

    def run(command, **options):
        ssh.append(json.loads(options["input"]))
        return SimpleNamespace(returncode=0, stdout=b'{"questions": []}')

    def call(config, request):
        local.append(request)
        return {"number": 3}

    monkeypatch.setattr(board.subprocess, "run", run)
    monkeypatch.setattr(board_service, "call", call)
    return SimpleNamespace(home=tmp_path, ssh=ssh, local=local)


def post(monkeypatch, capsys):
    monkeypatch.setattr(sys, "stdin", io.TextIOWrapper(io.BytesIO(json.dumps(QUESTION).encode())))
    code = board.main(["post", "--run", RUN])
    return code, capsys.readouterr()


@pytest.mark.parametrize("config", [None, 0o700, 0o775], ids=["no-folder", "private", "group"])
def test_machine_without_a_hosts_file_posts_to_its_local_board(away, monkeypatch, capsys, config):
    """Bug: a group-writable ~/.config without a hosts file reported an unsafe hosts file."""
    (away.home / hosts.HOSTS).unlink()
    (away.home / hosts.HOST_ALIAS).unlink()
    config_folder = away.home / ".config"
    for path in sorted(config_folder.rglob("*"), reverse=True):
        path.unlink() if path.is_file() else path.rmdir()
    config_folder.rmdir()
    if config is not None:
        config_folder.mkdir(mode=config)
        config_folder.chmod(config)
    code, output = post(monkeypatch, capsys)
    assert code == 0 and json.loads(output.out) == {"number": 3, "board": "local"}
    assert away.ssh == [] and output.err == ""


def test_hosts_file_without_a_board_group_posts_to_the_local_board(away, monkeypatch, capsys):
    """Bug: a private hosts file without a board group failed on the alias it never uses."""
    (away.home / hosts.HOSTS).write_text(json.dumps({"all": {"children": {"other": {}}}}))
    (away.home / hosts.HOST_ALIAS).chmod(0o664)
    code, output = post(monkeypatch, capsys)
    assert code == 0 and json.loads(output.out)["board"] == "local" and away.ssh == []


def test_hosts_file_behind_a_folder_that_cannot_be_searched_is_an_error(away, capsys):
    """Bug: a hosts file the client could not look up was reported as no board."""
    folder = (away.home / hosts.HOSTS).parent
    folder.chmod(0o600)
    try:
        assert board.main(["list", "--run", RUN]) == 1
    finally:
        folder.chmod(0o700)
    error = capsys.readouterr().err
    assert error.startswith("board: ") and "Permission denied" in error
    assert away.ssh == away.local == []


def test_machine_that_does_not_know_its_own_alias_asks_no_board(away, capsys):
    """Without its alias a machine cannot tell its own board from one on another machine."""
    (away.home / hosts.HOST_ALIAS).unlink()
    assert board.main(["list", "--run", RUN]) == 1
    assert "machine alias" in capsys.readouterr().err
    assert away.ssh == away.local == []


def test_machine_the_hosts_file_names_for_the_board_uses_its_own_socket(away, monkeypatch, capsys):
    """One machine runs everything, and its own board answers through its socket, never ssh."""
    settings = away.home / "decision-board.json"
    settings.write_text(json.dumps({"agent_socket": str(away.home / "agent.sock")}))
    settings.chmod(0o600)
    monkeypatch.setattr(board, "HOST_CONFIG", settings)
    place(away.home, "agent-host", "agent-host")
    code, output = post(monkeypatch, capsys)
    assert code == 0 and json.loads(output.out) == {"number": 3, "board": "remote"}
    assert away.ssh == []
    assert away.local == [{"op": "post", "environment": "", "question": QUESTION, "run": RUN}]


@pytest.mark.parametrize("entry", [hosts.HOSTS, hosts.HOST_ALIAS])
def test_folder_another_account_can_write_never_routes_the_board(away, monkeypatch, capsys, entry):
    """Bug: a group member could replace a private hosts or alias file through its folder."""
    shared = away.home / "shared"
    shared.mkdir(mode=0o700)
    (away.home / entry).rename(shared / "file")
    (away.home / entry).symlink_to(shared / "file")
    shared.chmod(0o770)
    code, output = post(monkeypatch, capsys)
    assert code == 1 and "another account can write" in output.err
    assert away.ssh == away.local == []
