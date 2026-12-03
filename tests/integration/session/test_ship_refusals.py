"""Shipping refuses a wrong destination or missing authority before any remote write."""

import sys

import pytest

from tests.support.ship_origin import BODY, OTHER, REMOTE, run


def leak_delivered(world):
    (world["repo"] / ".claude").mkdir()
    (world["repo"] / ".claude/session.md").write_text("delivered\n")
    world["git"]("add", "-f", ".claude/session.md")
    world["git"]("commit", "-qm", "Leak delivered configuration")


def refuse(world, monkeypatch, case):
    state, git, origin, other = world["state"], world["git"], world["origin"], world["tmp"] / "o"
    changes = {
        "commit-missing": (lambda: state.pop("commit"), "missing or invalid"),
        "shipping-missing": (lambda: state.pop("shipping"), "missing or invalid"),
        "directory": (lambda: state.update(directory=True), "missing or invalid"),
        "worktree": (lambda: state.update(worktree=str(other)), "repository identity differs"),
        "branch": (lambda: git("switch", "-qc", "other"), "current task branch changed"),
        "remote": (lambda: git("remote", "set-url", "origin", OTHER), "not the saved single"),
        "fetch-url": (  # push still reaches the saved remote, fetch and ls-remote read another
            lambda: (
                git("remote", "set-url", "origin", OTHER)
                or git("config", "remote.origin.pushurl", REMOTE)
            ),
            "not the saved single",
        ),
        "default": (lambda: setattr(origin, "default", "task"), "is main or the default branch"),
        "main": (  # main keeps consent also where GitHub defaults to another branch
            lambda: (
                git("branch", "-m", "main"),
                state["ship_target"].update(branch="main"),
                setattr(origin, "default", "trunk"),
            ),
            "is main or the default branch",
        ),
        "dirty": (
            lambda: ((world["repo"] / "x.py").write_text("x\n"), git("add", "x.py")),
            "commit the explicit",
        ),
        "no-review-line": (lambda: world.update(body="Task\n"), "exactly one independent"),
        "two-review-lines": (lambda: world.update(body=BODY * 2), "exactly one independent"),
        "external-review": (
            lambda: world.update(options=["--review-in-notes"]),
            "keep independent review",
        ),
        "external-markdown": (
            lambda: world.update(
                body="**Independent review:** invalid\n", options=["--review-in-notes"]
            ),
            "keep independent review",
        ),
        "external-indented": (
            lambda: world.update(
                body="  independent REVIEW: invalid\n", options=["--review-in-notes"]
            ),
            "keep independent review",
        ),
        "external-numbered": (
            lambda: world.update(
                body="1. Independent review: PASS - hidden\n", options=["--review-in-notes"]
            ),
            "keep independent review",
        ),
        "external-comment": (
            lambda: world.update(
                body="<!-- Independent review: PASS - hidden -->\n", options=["--review-in-notes"]
            ),
            "keep independent review",
        ),
        "git-dir": (lambda: monkeypatch.setenv("GIT_DIR", str(other)), "overrides: GIT_DIR"),
        "git-ssh": (lambda: monkeypatch.setenv("GIT_SSH_COMMAND", "ssh"), "GIT_SSH_COMMAND"),
        "detached": (lambda: git("switch", "-q", "--detach"), "HEAD is detached"),
        "verification": (lambda: setattr(origin, "fail", (sys.executable,)), "failed (1): boom"),
        "delivered": (lambda: leak_delivered(world), "delivered session configuration"),
    }
    changes[case][0]()  # apply the case, then return the reason it must be refused with
    return changes[case][1]


CASES = """commit-missing shipping-missing directory worktree branch remote fetch-url
default main dirty no-review-line two-review-lines external-review external-markdown
external-indented external-numbered external-comment git-dir git-ssh detached
verification delivered"""


@pytest.mark.parametrize("case", CASES.split())
def test_refusals_stop_before_any_remote_write(world, capsys, monkeypatch, case):
    """Bug: shipping reaches the wrong destination or ships without declared authority."""
    reason = refuse(world, monkeypatch, case)
    code, out, err = run(world, capsys)
    assert code == 1 and out == "" and err.startswith("SPINE BLOCKED: shipping:")
    assert reason in err
    assert world["origin"].writes() == []
