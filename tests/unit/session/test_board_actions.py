"""A verified button press approves its one exact action once, and nothing else approves."""

import json
from pathlib import Path
from types import SimpleNamespace
from urllib.parse import urlencode

import pytest

from slopmeister.session import board
from slopmeister.session.decision_board import action_commands
from slopmeister.session.decision_board import actions as board_actions
from slopmeister.session.decision_board import service as board_service
from slopmeister.session.decision_board import store as board_store
from slopmeister.session.decision_board import web as board_web
from tests.support.board import FORM, OPERATOR, ORIGIN, RUN, page, settings, token

PICKUP = ["pickup", "--board", "remote", "--run", RUN]
HEAD = "a" * 40
REMOTE = "git@github.com:owner/repo.git"
PUSH = {
    "kind": "push",
    "target": {"directory": "/work/repo", "remote": REMOTE, "branch": "task-1", "head": HEAD},
}
COMMIT_TARGET = {"directory": "/work/repo", "branch": "task-1", "head": HEAD, "tree": "d" * 40}
PUSH_COMMAND = (
    "python3 /work/repo/.claude/skills/deliver/scripts/deliver.py --push-only --cwd /work/repo"
)
GITHUB = {"forge": "github", "repository": "github.com/owner/repo", "pull_request": 7}
MERGE = {
    "kind": "merge",
    "target": GITHUB | {"branch": "main", "head": HEAD, "base": "b" * 40},
}
GITLAB = {"forge": "gitlab", "repository": "gitlab.example.com/group/sub/repo", "pull_request": 7}
GITLAB_UPDATE = {
    "kind": "pr-update",
    "target": GITLAB
    | {"updated_at": "2026-11-25T10:00:00Z", "title": "Add it", "body_file": "/w/b.md"},
    "text": "Ready.",
}
QUESTION = {"title": "Push the task branch?", "context": "One push."}


@pytest.fixture
def config(tmp_path, monkeypatch):
    """The page with a pinned phone and Mac, and the agent calls served from the same store."""
    config = settings(tmp_path, operator_phone_device_id="phone", operator_device_id="mac")
    store = Path(config["store"])
    device = SimpleNamespace(id="phone")
    node = lambda command, **kwargs: SimpleNamespace(  # noqa: E731
        stdout=json.dumps({"Node": {"StableID": device.id, "Addresses": ["192.0.2.3/32"]}}).encode()
    )
    monkeypatch.setattr(board_web.subprocess, "run", node)
    monkeypatch.setattr(
        board,
        "_ask",
        lambda args, request, board_name: board_service.AGENT[request["op"]](
            store, (RUN, ""), request
        ),
    )
    return config | {"device": device}


def post(config, *listed, **changes):
    return board_store.post(
        Path(config["store"]), (RUN, ""), (QUESTION | {"actions": list(listed)} | changes, "")
    )


VIEW = {"Origin": ORIGIN, board_web.LOGIN_HEADER: OPERATOR, "X-Forwarded-For": "192.0.2.3"}


def press(config, number, **fields):
    """One press as Ikarus Decisions sends it through the data route."""
    body = urlencode({"token": token(Path(config["store"]), number)} | fields).encode()
    headers = VIEW | {"Content-Type": FORM, "Content-Length": len(body)}
    return page(config, "POST", f"/api/answer/{number}", headers, body)


def shown(config, number):
    """The open question as the data route gives it to Ikarus Decisions to show."""
    listed = json.loads(page(config, "GET", "/api/questions", VIEW).text)["questions"]
    return next(question for question in listed if question["number"] == number)


def pickup(tmp_path, capsys, number, expected, *flags, mode=0o600):
    path = tmp_path / "expect.json"
    path.write_text(json.dumps(expected))
    path.chmod(mode)
    code = board.main([*PICKUP, "--number", str(number), *flags, "--expect", str(path)])
    return code, json.loads(capsys.readouterr().out or "null")


def test_tracer_phone_press_approves_the_shown_push_once(config, tmp_path, capsys):
    number = post(config, PUSH)
    [action] = shown(config, number)["actions"]
    assert action["command"] == PUSH_COMMAND and action["target"]["remote"] == REMOTE
    assert press(config, number, action="1").status == 200
    code, printed = pickup(tmp_path, capsys, number, PUSH | {"text": ""}, "--once")
    assert code == 0 and printed["approved"]["kind"] == "push"
    assert printed["approved"]["command"] == PUSH_COMMAND
    again, _ = pickup(tmp_path, capsys, number, PUSH | {"text": ""}, "--once")
    assert again == 1


def test_press_approves_only_its_own_action(config, tmp_path, capsys):
    number = post(config, PUSH, MERGE)
    assert press(config, number, action="2").status == 200
    code, printed = pickup(tmp_path, capsys, number, PUSH | {"text": ""}, "--once")
    assert code == 1 and printed["approved"] is None
    assert "value" not in json.dumps(printed) and "source" not in json.dumps(printed)


def test_press_without_a_verified_source_is_not_saved(config, tmp_path, capsys):
    number = post(config, PUSH)
    config["device"].id = "laptop"
    refused = press(config, number, action="1")
    assert (
        refused.status == 400 and "phone, Mac or local board" in json.loads(refused.text)["error"]
    )
    request = board_store.ReadRequest(RUN, number)
    assert board_store.read(Path(config["store"]), request)["answer"] is None
    assert press(config, number, note="Not this one").status == 200
    code, printed = pickup(tmp_path, capsys, number, PUSH | {"text": ""}, "--once")
    assert code == 1 and printed == {"number": number, "approved": None, "note": "Not this one"}


@pytest.mark.parametrize("source", [None, "login", "laptop"])
def test_stored_press_without_a_verified_source_approves_nothing(source):
    """Older or hand-made records reach pickup too, so pickup checks the source again."""
    listed = board_actions.actions([PUSH], has_options=False)
    answer = {"type": "action", "value": 1, "note": "", "source": source}
    approved, refused, reason = board_actions.approve({"actions": listed, "answer": answer}, PUSH)
    assert approved == refused == [] and "verified" in reason


@pytest.mark.parametrize(
    "fresh",
    [
        {"head": "c" * 40},
        {"branch": "task-2"},
        {"directory": "/work/other"},
        {"remote": "https://example.com/other/repo.git"},
    ],
)
def test_stale_target_approves_nothing(config, tmp_path, capsys, fresh):
    number = post(config, PUSH)
    assert press(config, number, action="1").status == 200
    expected = PUSH | {"target": PUSH["target"] | fresh, "text": ""}
    assert pickup(tmp_path, capsys, number, expected, "--once")[0] == 1


def test_merge_shows_its_base_branch_and_a_retarget_approves_nothing(config, tmp_path, capsys):
    """A retarget to another branch at the same commit must not reuse the press."""
    number = post(config, MERGE)
    assert shown(config, number)["actions"][0]["target"]["branch"] == "main"
    assert press(config, number, action="1").status == 200
    retargeted = MERGE | {"target": MERGE["target"] | {"branch": "production"}, "text": ""}
    code, printed = pickup(tmp_path, capsys, number, retargeted, "--once")
    assert code == 1 and printed["approved"] is None


@pytest.mark.parametrize(
    "changed", [b"First line\r\nSecond line\n", b"First line\nSecond line\r\n"]
)
def test_changed_line_endings_in_the_body_file_approve_nothing(config, tmp_path, capsys, changed):
    """The forge client sends the file bytes, so a carriage return is a change, also the last."""
    body = tmp_path / "body.md"
    body.write_bytes(b"First line\nSecond line\n")
    target = GITHUB | {"body_file": str(body)}
    comment = {"kind": "pr-comment", "target": target, "text": "First line\nSecond line\n"}
    number = post(config, comment)
    assert press(config, number, action="1").status == 200
    body.write_bytes(changed)
    code, printed = pickup(tmp_path, capsys, number, comment, "--once")
    assert code == 1 and printed["approved"] is None


def test_changed_body_file_or_pull_request_approves_nothing(config, tmp_path, capsys):
    body = tmp_path / "body.md"
    body.write_text("Ready for review.\n")
    target = GITHUB | {
        "updated_at": "2026-11-25T10:00:00Z",
        "title": "Add buttons",
        "body_file": str(body),
    }
    update = {"kind": "pr-update", "target": target, "text": "Ready for review.\n"}
    number = post(config, update)
    assert press(config, number, action="1").status == 200
    later = update | {"target": target | {"updated_at": "2026-11-25T10:05:00Z"}}
    assert pickup(tmp_path, capsys, number, later, "--once")[0] == 1
    number = post(config, update)
    assert press(config, number, action="1").status == 200
    body.write_text("Something else.\n")
    code, printed = pickup(tmp_path, capsys, number, update, "--once")
    assert code == 1 and printed["approved"] is None


def test_body_file_with_text_beyond_the_read_limit_approves_nothing(config, tmp_path, capsys):
    """Padding past the limit must not hide a tail the operator never saw."""
    body = tmp_path / "body.md"
    body.write_text("Shown.\n")
    target = GITHUB | {"body_file": str(body)}
    comment = {"kind": "pr-comment", "target": target, "text": "Shown.\n"}
    number = post(config, comment)
    assert press(config, number, action="1").status == 200
    body.write_text("Shown." + " " * board_actions.MAX_BODY + "Unshown.\n")
    code, printed = pickup(tmp_path, capsys, number, comment, "--once")
    assert code == 1 and printed["approved"] is None


def test_plain_read_and_plain_pickup_reveal_no_press(config, tmp_path, capsys):
    number = post(config, PUSH)
    assert press(config, number, action="1").status == 200
    read = board_store.read(Path(config["store"]), board_store.ReadRequest(RUN, number))["answer"]
    assert read["matched"] is None and read["note"] == ""
    assert "value" not in read and "source" not in read
    assert board.main([*PICKUP, "--number", str(number)]) == 1
    assert json.loads(capsys.readouterr().out)["approved"] is None
    assert board.main([*PICKUP, "--number", str(number), "--expect", "/x"]) == 1
    missing = [*PICKUP, "--number", str(number), "--once", "--expect", "/missing"]
    assert board.main(missing) == 1
    code, printed = pickup(tmp_path, capsys, number, PUSH | {"text": ""}, "--once")
    assert code == 0 and printed["approved"]["command"] == PUSH_COMMAND


def test_take_without_a_matching_expect_reveals_no_press(config):
    """The agent socket's take is the boundary, so it matches before it shows a press."""
    store = Path(config["store"])
    for expect in (None, PUSH | {"text": "", "target": PUSH["target"] | {"head": "c" * 40}}):
        number = post(config, PUSH)
        assert press(config, number, action="1").status == 200
        request = {"number": number} | ({"expect": expect} if expect else {})
        answer = board_service.AGENT["take"](store, (RUN, ""), request)["answer"]
        assert answer["matched"] is None and "value" not in answer and "source" not in answer
        with pytest.raises(board_store.Refused):
            board_store.read(store, board_store.ReadRequest(RUN, number))


def test_take_match_is_no_approval_until_pickup_checks_the_body_file(config, tmp_path):
    """Another reader of the take must not treat a match as approval of a changed body."""
    body = tmp_path / "body.md"
    body.write_text("Ready.\n")
    comment = {
        "kind": "pr-comment",
        "target": GITHUB | {"body_file": str(body)},
        "text": "Ready.\n",
    }
    number = post(config, comment)
    assert press(config, number, action="1").status == 200
    body.write_text("Changed.\n")
    request = {"number": number, "expect": comment}
    answer = board_service.AGENT["take"](Path(config["store"]), (RUN, ""), request)["answer"]
    assert "approved" not in answer and answer["matched"]["kind"] == "pr-comment"


def test_expect_on_an_ordinary_question_keeps_its_answer(config, tmp_path, capsys):
    store = Path(config["store"])
    number = board_store.post(store, (RUN, ""), (QUESTION | {"options": ["Yes", "No"]}, ""))
    assert press(config, number, choice="1").status == 200
    code, printed = pickup(tmp_path, capsys, number, PUSH | {"text": ""}, "--once")
    assert code == 1 and printed is None
    assert board_store.read(store, board_store.ReadRequest(RUN, number))["answer"]["choice"] == 1


@pytest.mark.parametrize(
    ("action", "command"),
    [
        (
            {
                "kind": "commit",
                "target": COMMIT_TARGET,
                "text": "Add buttons",
            },
            "git -C /work/repo commit --message 'Add buttons'",
        ),
        (MERGE, f"gh pr merge 7 --repo github.com/owner/repo --merge --match-head-commit {HEAD}"),
        (
            {
                "kind": "pr-comment",
                "target": GITHUB | {"body_file": "/w/c.md"},
                "text": "Done; see $(ls)",
            },
            "gh pr comment 7 --repo github.com/owner/repo --body-file /w/c.md",
        ),
        (
            MERGE | {"target": GITLAB | {"branch": "main", "head": HEAD, "base": "b" * 40}},
            f"glab mr merge 7 --repo https://gitlab.example.com/group/sub/repo --sha {HEAD}"
            " --auto-merge=false --yes",
        ),
        (
            {
                "kind": "pr-update",
                "target": GITLAB
                | {"updated_at": "2026-11-25T10:00:00.123Z", "title": "Add it"}
                | {"body_file": "/w/b.md"},
                "text": "Body",
            },
            "glab mr update 7 --repo https://gitlab.example.com/group/sub/repo --title 'Add it'"
            " --description-file /w/b.md --yes",
        ),
        (
            {
                "kind": "pr-comment",
                "target": GITLAB | {"body_file": "/w/c.md"},
                "text": "Done; $(x)",
            },
            "glab mr note create 7 --repo https://gitlab.example.com/group/sub/repo"
            " --message 'Done; $(x)'",
        ),
    ],
    ids=["commit", "merge", "comment", "gitlab-merge", "gitlab-update", "gitlab-comment"],
)
def test_each_kind_gets_its_one_fixed_command(config, action, command):
    number = post(config, action)
    listed = board_store.read(Path(config["store"]), board_store.ReadRequest(RUN, number))[
        "actions"
    ]
    assert [item["command"] for item in listed] == [command]


@pytest.mark.parametrize(("skill", "entry"), [("ship", "ship.py"), ("deliver", "deliver.py")])
def test_push_names_the_helper_its_session_holds(tmp_path, skill, entry):
    """Bug: a session launched before the rename gets an approved push for a helper it lacks."""
    helper = tmp_path / ".claude/skills" / skill / "scripts" / entry
    helper.parent.mkdir(parents=True)
    helper.write_text("")
    action = {"kind": "push", "target": PUSH["target"] | {"directory": str(tmp_path)}}
    assert action_commands.command(action).startswith(f"python3 {helper} --push-only")


@pytest.mark.parametrize(
    "question",
    [
        {"actions": [PUSH | {"kind": "deploy"}]},
        {"actions": [PUSH | {"command": "git push --force"}]},
        {"actions": [PUSH | {"target": PUSH["target"] | {"branch": "+main"}}]},
        {"actions": [PUSH | {"target": PUSH["target"] | {"branch": "-f"}}]},
        {"actions": [PUSH | {"target": PUSH["target"] | {"branch": "task.lock"}}]},
        {"actions": [PUSH | {"target": PUSH["target"] | {"mirror": REMOTE}}]},
        {"actions": [PUSH | {"target": PUSH["target"] | {"remote": "origin"}}]},
        {"actions": [PUSH | {"target": PUSH["target"] | {"remote": "https://u:t@x.com/o/r"}}]},
        {"actions": [PUSH | {"target": PUSH["target"] | {"remote": f"{REMOTE}\n{REMOTE}"}}]},
        {"actions": [PUSH | {"target": PUSH["target"] | {"directory": "/work/\ud800"}}]},
        {"actions": [PUSH | {"kind": ["push"]}]},
        {"actions": [MERGE | {"target": MERGE["target"] | {"base": "main"}}]},
        {"actions": [MERGE | {"target": MERGE["target"] | {"repository": 7}}]},
        {"actions": [PUSH | {"target": PUSH["target"] | {"directory": "relative"}}]},
        {"actions": [PUSH | {"text": "unexpected"}]},
        {"actions": [MERGE | {"target": MERGE["target"] | {"pull_request": "7; rm"}}]},
        {"actions": [{"kind": "commit", "target": COMMIT_TARGET, "text": "a\nb"}]},
        {"actions": [MERGE | {"target": MERGE["target"] | {"forge": "gitea"}}]},
        {"actions": [MERGE | {"target": MERGE["target"] | {"repository": "owner/repo"}}]},
        {"actions": [MERGE | {"target": MERGE["target"] | {"repository": "github.com/a/b/c"}}]},
        {"actions": [MERGE | {"target": GITLAB | {"repository": "gitlab.example.com/g/../p"}}]},
        {
            "actions": [
                {"kind": "pr-comment", "target": GITLAB | {"body_file": "/w/c"}, "text": "/merge"}
            ]
        },
        {"actions": [GITLAB_UPDATE | {"text": "Ready.\n  /approve"}]},
        {"actions": [PUSH], "options": ["Yes", "No"]},
        {"actions": [PUSH], "input": {"type": "number", "min": 1, "max": 5}},
        {"actions": [PUSH] * 4},
        {"actions": []},
    ],
    ids=[
        "unknown-kind",
        "command-field",
        "refspec-branch",
        "option-branch",
        "lock-branch",
        "extra-target-key",
        "remote-name",
        "remote-password",
        "two-push-urls",
        "unpaired-surrogate-path",
        "list-kind",
        "base-branch-name",
        "number-repository",
        "relative-directory",
        "push-text",
        "pull-request-text",
        "two-line-commit",
        "unknown-forge",
        "repository-without-host",
        "github-nested-path",
        "dot-dot-segment",
        "gitlab-comment-quick-action",
        "gitlab-description-quick-action",
        "with-options",
        "with-input",
        "too-many",
        "none",
    ],
)
def test_post_refuses_a_widened_or_malformed_action(config, question):
    with pytest.raises(board_store.Refused):
        board_store.post(Path(config["store"]), (RUN, ""), (QUESTION | question, ""))
