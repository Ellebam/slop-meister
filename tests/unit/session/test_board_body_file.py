"""A pull request body file is approved only as the exact bytes the operator saw."""

from pathlib import Path

import pytest

from slopmeister.session import board_actions, board_service
from tests.support.board import OPERATOR, RUN, page
from tests.unit.session.test_board_actions import GITHUB, config, pickup, post, press

__all__ = ["config"]


def private_body(folder: Path, text: str) -> Path:
    body = folder / "body.md"
    body.write_text(text)
    body.chmod(0o600)
    return body


@pytest.mark.parametrize(
    "folder_mode,file_mode,reason",
    [
        (0o700, 0o600, ""),
        (0o700, 0o620, "unsafe body file, another account can write"),
        (0o700, 0o602, "unsafe body file, another account can write"),
        (0o770, 0o600, "unsafe body file, another account can write"),
        (0o1770, 0o600, "unsafe body file, another account can write"),
    ],
    ids=["private", "group-file", "world-file", "group-folder", "own-sticky-folder"],
)
def test_body_file_another_account_can_change_is_refused(tmp_path, folder_mode, file_mode, reason):
    """Bug: the command reads the body file after pickup, so another account could swap the text."""
    folder = tmp_path / "scratch"
    folder.mkdir()
    body = private_body(folder, "Ready.\n")
    body.chmod(file_mode)
    folder.chmod(folder_mode)
    pressed = {"target": {"body_file": str(body)}, "text": "Ready.\n"}
    assert board_actions.body_differs(pressed).startswith(reason)
    assert bool(board_actions.body_differs(pressed)) == bool(reason)


@pytest.mark.parametrize(
    "changed", [b"First line\r\nSecond line\n", b"First line\nSecond line\r\n"]
)
def test_changed_line_endings_in_the_body_file_approve_nothing(config, tmp_path, capsys, changed):
    """The forge client sends the file bytes, so a carriage return is a change, also the last."""
    body = private_body(tmp_path, "First line\nSecond line\n")
    target = GITHUB | {"body_file": str(body)}
    comment = {"kind": "pr-comment", "target": target, "text": "First line\nSecond line\n"}
    number = post(config, comment)
    assert press(config, number, action="1").status == 303
    body.write_bytes(changed)
    code, printed = pickup(tmp_path, capsys, number, comment, "--once")
    assert code == 1 and printed["approved"] is None


def test_changed_body_file_or_pull_request_approves_nothing(config, tmp_path, capsys):
    body = private_body(tmp_path, "Ready for review.\n")
    target = GITHUB | {
        "updated_at": "2026-11-25T10:00:00Z",
        "title": "Add buttons",
        "body_file": str(body),
    }
    update = {"kind": "pr-update", "target": target, "text": "Ready for review.\n"}
    number = post(config, update)
    assert press(config, number, action="1").status == 303
    later = update | {"target": target | {"updated_at": "2026-11-25T10:05:00Z"}}
    assert pickup(tmp_path, capsys, number, later, "--once")[0] == 1
    number = post(config, update)
    assert press(config, number, action="1").status == 303
    body.write_text("Something else.\n")
    code, printed = pickup(tmp_path, capsys, number, update, "--once")
    assert code == 1 and printed["approved"] is None


def test_title_update_keeps_an_empty_description(config, tmp_path, capsys):
    """Bug: an empty new body was refused, so a title change could not keep an empty description."""
    body = private_body(tmp_path, "")
    target = GITHUB | {
        "updated_at": "2026-11-25T10:00:00Z",
        "title": "Add buttons",
        "body_file": str(body),
    }
    update = {"kind": "pr-update", "target": target, "text": ""}
    number = post(config, update)
    headers = {board_service.LOGIN_HEADER: OPERATOR, "X-Forwarded-For": "192.0.2.3"}
    assert "the description becomes empty" in page(config, "GET", "/", headers).text
    assert press(config, number, action="1").status == 303
    code, printed = pickup(tmp_path, capsys, number, update, "--once")
    assert code == 0 and printed["approved"]["command"].endswith(f"--body-file {body}")


def test_body_file_with_text_beyond_the_read_limit_approves_nothing(config, tmp_path, capsys):
    """Padding past the limit must not hide a tail the operator never saw."""
    body = private_body(tmp_path, "Shown.\n")
    target = GITHUB | {"body_file": str(body)}
    comment = {"kind": "pr-comment", "target": target, "text": "Shown.\n"}
    number = post(config, comment)
    assert press(config, number, action="1").status == 303
    body.write_text("Shown." + " " * board_actions.MAX_BODY + "Unshown.\n")
    code, printed = pickup(tmp_path, capsys, number, comment, "--once")
    assert code == 1 and printed["approved"] is None


def test_take_match_is_no_approval_until_pickup_checks_the_body_file(config, tmp_path):
    """Another reader of the take must not treat a match as approval of a changed body."""
    body = private_body(tmp_path, "Ready.\n")
    comment = {
        "kind": "pr-comment",
        "target": GITHUB | {"body_file": str(body)},
        "text": "Ready.\n",
    }
    number = post(config, comment)
    assert press(config, number, action="1").status == 303
    body.write_text("Changed.\n")
    request = {"number": number, "expect": comment}
    answer = board_service.AGENT["take"](Path(config["store"]), (RUN, ""), request)["answer"]
    assert "approved" not in answer and answer["matched"]["kind"] == "pr-comment"
