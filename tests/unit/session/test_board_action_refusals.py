"""Posting refuses an action that is wider than its kind or not exactly the one shown."""

from pathlib import Path

import pytest

from slopmeister.session import board_store
from tests.support.board import RUN, settings
from tests.unit.session.test_board_actions import (
    COMMIT_TARGET,
    GITHUB,
    GITLAB,
    GITLAB_UPDATE,
    MERGE,
    PUSH,
    QUESTION,
    REMOTE,
)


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
        {"actions": [{"kind": "commit", "target": COMMIT_TARGET, "text": "Add buttons\n"}]},
        {"actions": [{"kind": "commit", "target": COMMIT_TARGET, "text": "Add\rbuttons"}]},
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
        {"actions": [GITLAB_UPDATE | {"target": GITLAB_UPDATE["target"] | {"title": "Ready "}}]},
        {
            "actions": [
                GITLAB_UPDATE | {"target": GITLAB_UPDATE["target"] | {"title": "Add\rbuttons"}}
            ]
        },
        {"actions": [{"kind": "pr-comment", "target": GITHUB | {"body_file": "/w/c"}, "text": ""}]},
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
        "commit-with-newline",
        "commit-with-carriage-return",
        "unknown-forge",
        "repository-without-host",
        "github-nested-path",
        "dot-dot-segment",
        "gitlab-comment-quick-action",
        "gitlab-description-quick-action",
        "title-with-space",
        "title-with-carriage-return",
        "empty-comment",
        "with-options",
        "with-input",
        "too-many",
        "none",
    ],
)
def test_post_refuses_a_widened_or_malformed_action(tmp_path, question):
    store = Path(settings(tmp_path)["store"])
    with pytest.raises(board_store.Refused):
        board_store.post(store, (RUN, ""), QUESTION | question)
