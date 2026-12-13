"""Pickup trusts only an expect file this account alone controls, and matches it exactly."""

import json
import os
from pathlib import Path

import pytest

from slopmeister.session import board, remote_ssh
from slopmeister.session.decision_board import store as board_store
from tests.unit.session import test_board_actions as single
from tests.unit.session.test_board_actions import (
    COMMIT_TARGET,
    GITHUB,
    PICKUP,
    PUSH,
    PUSH_COMMAND,
    QUESTION,
    RUN,
    pickup,
    post,
    press,
)

# The same page, pinned devices and agent calls as the single-button tests.
config = single.config


def test_expect_file_another_account_can_change_approves_nothing(config, tmp_path, capsys):
    """Bug: pickup trusted an expect file that another account could write before the take."""
    number = post(config, PUSH)
    assert press(config, number, action="1").status == 200
    code, printed = pickup(tmp_path, capsys, number, PUSH | {"text": ""}, "--once", mode=0o664)
    assert code == 1 and printed is None
    shared = tmp_path / "shared"
    shared.mkdir(mode=0o777)
    shared.chmod(0o777)
    expect = shared / "expect.json"
    expect.write_text(json.dumps(PUSH | {"text": ""}))
    expect.chmod(0o600)
    assert board.main([*PICKUP, "--number", str(number), "--once", "--expect", str(expect)]) == 1
    assert "another account can write" in capsys.readouterr().err
    code, printed = pickup(tmp_path, capsys, number, PUSH | {"text": ""}, "--once")
    assert code == 0 and printed["approved"]["command"] == PUSH_COMMAND


def test_named_pipe_as_expect_file_is_refused_without_waiting(config, tmp_path, capsys):
    """Bug: a named pipe as the expect file blocked pickup on its open."""
    number = post(config, PUSH)
    pipe = tmp_path / "expect.json"
    os.mkfifo(pipe, 0o600)
    assert board.main([*PICKUP, "--number", str(number), "--once", "--expect", str(pipe)]) == 1
    assert "unsafe expect file" in capsys.readouterr().err


def test_expect_without_text_matches_an_action_that_takes_none(config, tmp_path, capsys):
    """Bug: a fresh read of a push without a text key never matched the stored empty text."""
    number = post(config, PUSH)
    assert press(config, number, action="1").status == 200
    code, printed = pickup(tmp_path, capsys, number, PUSH, "--once")
    assert code == 0 and printed["approved"]["command"] == PUSH_COMMAND


def test_title_update_keeps_an_empty_description(config, tmp_path, capsys):
    """Bug: an empty new body was refused, so a title change could not keep an empty description."""
    body = tmp_path / "body.md"
    body.write_text("")
    body.chmod(0o600)
    target = GITHUB | {
        "updated_at": "2026-11-25T10:00:00Z",
        "title": "Add buttons",
        "body_file": str(body),
    }
    update = {"kind": "pr-update", "target": target, "text": ""}
    number = post(config, update)
    assert press(config, number, action="1").status == 200
    code, printed = pickup(tmp_path, capsys, number, update, "--once")
    assert code == 0 and printed["approved"]["command"].endswith(f"--body-file {body}")


@pytest.mark.parametrize("text", ["Add it\rand more", " Add it", "Add it\u2028and more"])
def test_commit_message_is_one_line_kept_exactly(config, text):
    """Bug: only a newline was refused, so another line break or padding changed the message."""
    action = {"kind": "commit", "target": COMMIT_TARGET, "text": text}
    with pytest.raises(board_store.Refused):
        board_store.post(Path(config["store"]), (RUN, ""), (QUESTION | {"actions": [action]}, ""))


@pytest.mark.parametrize(
    "folder_mode,file_mode,refused",
    [(0o700, 0o600, False), (0o700, 0o620, True), (0o770, 0o600, True), (0o1770, 0o600, True)],
    ids=["private", "group-file", "group-folder", "own-sticky-folder"],
)
def test_body_file_another_account_can_change_is_refused(
    monkeypatch, tmp_path, folder_mode, file_mode, refused
):
    """Bug: the command reads the body file after pickup, so another account could swap the text."""
    monkeypatch.setattr(remote_ssh, "_private_group", lambda gid: False)
    folder = tmp_path / "scratch"
    folder.mkdir()
    body = folder / "body.md"
    body.write_text("Ready.\n")
    body.chmod(file_mode)
    folder.chmod(folder_mode)
    reason = board._body_differs({"target": {"body_file": str(body)}, "text": "Ready.\n"})
    assert reason.startswith("unsafe body file, another account can write") == refused
    assert bool(reason) == refused


def test_body_file_below_folders_of_the_own_private_group_is_read(monkeypatch, tmp_path):
    """Bug: under umask 002 each folder above the scratch folder is 775, so pickup was refused."""
    folder = tmp_path / "dev" / "scratch"
    folder.mkdir(parents=True)
    # On macOS, /private/tmp creates directories under gid 0 rather than os.getgid().
    parent_gid = (tmp_path / "dev").stat().st_gid
    monkeypatch.setattr(remote_ssh, "_private_group", lambda gid: gid == parent_gid)
    (tmp_path / "dev").chmod(0o775)
    folder.chmod(0o700)
    body = folder / "body.md"
    body.write_text("Ready.\n")
    body.chmod(0o600)
    assert board._body_differs({"target": {"body_file": str(body)}, "text": "Ready.\n"}) == ""
    body.chmod(0o660)
    assert board._body_differs({"target": {"body_file": str(body)}, "text": "Ready.\n"})
