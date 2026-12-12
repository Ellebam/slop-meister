"""Every tool reviews every tool: nine worker and reviewer pairs, agy read-only and bound to the
reviewed head, and one Neon fix round per new head."""

import json
import os
from pathlib import Path
import signal
import subprocess
import sys
import time
import uuid

import pytest

from slopmeister.agy import native
from slopmeister.check import ownership
from slopmeister.review import cli
from slopmeister.review.config import load_config
from slopmeister.review.process import CommandResult
from slopmeister.review.schema import ReviewDirection
from slopmeister.review.state import save_result
from slopmeister.session import launch_identity
from slopmeister.spine import candidate
from tests.support.repos import git, scratch_repo
from tests.support.review_helpers import CLEAN_LENS, finding
from tests.support.subjects import freeze

REPO = Path(__file__).resolve().parents[3]
TOOLS = ("claude", "codex", "agy")
FAULT = "    return x"


def _worker(monkeypatch, tmp_path: Path, tool: str) -> Path:
    workspace = scratch_repo(tmp_path / "pair-task")
    monkeypatch.chdir(workspace)
    session = str(uuid.uuid4())
    monkeypatch.setenv("CODEX_THREAD_ID", session)
    monkeypatch.setenv("SLOPMEISTER_SESSION_WORKSPACE", str(workspace))
    launch_identity.write(workspace, (workspace.name, tool, session))
    return workspace


def _must_fix(path: str, line: int, quote: str) -> str:
    return json.dumps(
        {"findings": [finding(path, line, "MUST-FIX", quote)], "security_lens": CLEAN_LENS}
    )


CLEAN = json.dumps({"findings": [], "security_lens": CLEAN_LENS})


class Reviewer:
    """Answers in each reviewer CLI's own output shape and records every start."""

    def __init__(self, review_json: str = CLEAN) -> None:
        self.review_json, self.argv = review_json, []

    def __call__(self, argv, **options):
        self.argv.append(list(argv))
        tool = Path(argv[0]).name
        if tool == "claude":
            stdout = json.dumps({"type": "result", "is_error": False, "result": self.review_json})
        elif tool == "agy":
            stdout = json.dumps({"structured_output": json.loads(self.review_json)})
        else:
            stdout = self.review_json
        return CommandResult(0, stdout)


def _review(workspace: Path, direction: str, mode: str = "plan", *tail: str) -> int:
    return cli.main(["review", "--direction", direction, "--mode", mode,
                     "--cwd", str(workspace), "--prompt", "Review.", *tail])  # fmt: skip


@pytest.mark.parametrize("worker", TOOLS)
@pytest.mark.parametrize("reviewer", TOOLS)
def test_pair_starts_the_reviewer_on_its_reviewer_model(
    monkeypatch, tmp_path, capsys, worker, reviewer
):
    workspace = _worker(monkeypatch, tmp_path, worker)
    stand_in = Reviewer(_must_fix("README.md", 1, "scratch"))
    monkeypatch.setattr(cli, "owned_reviewer_runner", stand_in)
    assert _review(workspace, f"{worker}-to-{reviewer}") == 1
    [argv] = stand_in.argv
    model, effort = load_config().for_direction(ReviewDirection(f"{worker}-to-{reviewer}"))
    assert argv[0] == reviewer and argv[argv.index("--model") + 1] == model
    gate = capsys.readouterr().out
    assert "**Status:** MUST_FIX" in gate and "scratch" in gate and "Withheld" not in gate


def test_seeded_fault_from_agy_blocks_and_replays_without_a_second_start(
    monkeypatch, tmp_path, capsys
):
    workspace = _worker(monkeypatch, tmp_path, "claude")
    (workspace / "sign.py").write_text(f"def negate(x):\n{FAULT}\n")
    git(workspace, "add", "sign.py")
    git(workspace, "commit", "-qm", "Add negate")
    stand_in = Reviewer(_must_fix("sign.py", 2, FAULT))
    monkeypatch.setattr(cli, "owned_reviewer_runner", stand_in)
    assert _review(workspace, "claude-to-agy", "diff") == 1
    gate = capsys.readouterr().out
    assert "**Status:** MUST_FIX" in gate and FAULT in gate and "Withheld" not in gate
    [argv] = stand_in.argv
    assert argv[argv.index("--mode") + 1] == "plan" and "--sandbox" in argv
    assert "--disable-slash-commands" in argv and "--dangerously-skip-permissions" not in argv
    assert json.loads(argv[argv.index("--settings") + 1])["useG1Credits"] is False
    assert _review(workspace, "claude-to-agy", "diff") == 1
    assert capsys.readouterr().out == gate and len(stand_in.argv) == 1


def test_neon_round_binds_to_its_head_and_one_replace_opens_the_fix_head(
    monkeypatch, tmp_path, capsys
):
    workspace = _worker(monkeypatch, tmp_path, "claude")
    reviews = workspace / ".git/slopmeister-config/reviews"
    codex = reviews / f"{workspace.name}-diff.json"
    save_result(codex, "Codex diff check gate", (0, None))
    stand_in = Reviewer()
    monkeypatch.setattr(cli, "owned_reviewer_runner", stand_in)
    assert _review(workspace, "claude-to-agy", "diff") == 0
    assert _review(workspace, "claude-to-agy", "diff") == 0 and len(stand_in.argv) == 1
    (workspace / "README.md").write_text("fixed\n")
    git(workspace, "commit", "-qam", "Fix")
    capsys.readouterr()
    assert _review(workspace, "claude-to-agy", "diff") == 1
    assert "candidate differs from final review result" in capsys.readouterr().out
    assert _review(workspace, "claude-to-codex", "diff") == 0
    assert "Codex diff check gate" in capsys.readouterr().out
    replace = ["replace", "--mode", "diff", "--direction", "claude-to-agy", "--cwd", "."]
    assert cli.main(replace) == 0
    assert _review(workspace, "claude-to-agy", "diff") == 0 and len(stand_in.argv) == 2
    assert codex.is_file() and stand_in.argv[1][0] == "agy"


def test_neon_on_a_revised_directory_subject_starts_agy_again(monkeypatch, tmp_path):
    workspace = tmp_path / "directory-task"
    workspace.mkdir()
    monkeypatch.chdir(workspace)
    monkeypatch.setenv("CODEX_THREAD_ID", session := str(uuid.uuid4()))
    monkeypatch.setenv("SLOPMEISTER_SESSION_WORKSPACE", str(workspace))
    launch_identity.write(workspace, (workspace.name, "claude", session))
    subject = tmp_path / "subject"
    subject.mkdir()
    (subject / "note.md").write_text("first\n")
    first = freeze(subject, [{"path": "note.md"}], tmp_path / "first/subject.json")
    stand_in = Reviewer()
    monkeypatch.setattr(cli, "owned_reviewer_runner", stand_in)
    argv = ["review", "--direction", "claude-to-agy", "--mode", "diff", "--prompt", "Review.",
            "--subject-manifest", str(first.manifest)]  # fmt: skip
    assert cli.main(argv) == 0 and cli.main(argv) == 0 and len(stand_in.argv) == 1
    (subject / "note.md").write_text("second\n")
    second = freeze(subject, [{"path": "note.md"}], tmp_path / "second/subject.json")
    argv[-1] = str(second.manifest)
    assert cli.main(argv) == 1 and len(stand_in.argv) == 1
    assert cli.main(["replace", "--mode", "diff", "--direction", "claude-to-agy",
                     "--subject-manifest", str(second.manifest)]) == 0  # fmt: skip
    assert cli.main(argv) == 0 and len(stand_in.argv) == 2


def test_a_head_that_moves_during_the_review_saves_no_result(monkeypatch, tmp_path, capsys):
    workspace = _worker(monkeypatch, tmp_path, "claude")

    def reviewer(argv, **options):
        git(workspace, "commit", "-q", "--allow-empty", "-m", "Moved")
        return Reviewer()(argv, **options)

    monkeypatch.setattr(cli, "owned_reviewer_runner", reviewer)
    assert _review(workspace, "claude-to-agy", "diff") == 1
    assert "changed during the review" in capsys.readouterr().out
    reviews = workspace / ".git/slopmeister-config/reviews"
    assert not (reviews / f"{workspace.name}-diff-agy.json").exists()


def test_agy_reads_the_frozen_candidate_and_not_a_later_edit(monkeypatch, tmp_path, capsys):
    """With commits denied, agy reviews the frozen candidate in a copy that is removed after."""
    workspace = _worker(monkeypatch, tmp_path, "codex")
    (workspace / "README.md").write_text("frozen\n")
    frozen = candidate.freeze(workspace, workspace.name)
    (workspace / "README.md").write_text("edited after the freeze\n")
    seen = {}

    def reviewer(argv, **options):
        seen["cwd"] = Path(options["cwd"])
        seen["text"] = (seen["cwd"] / "README.md").read_text()
        return Reviewer()(argv, **options)

    monkeypatch.setattr(cli, "owned_reviewer_runner", reviewer)
    assert _review(workspace, "codex-to-agy", "diff", "--candidate") == 0
    assert seen["text"] == "frozen\n" and not seen["cwd"].exists()
    assert not seen["cwd"].is_relative_to(workspace)
    saved = json.loads(
        (workspace / f".git/slopmeister-config/reviews/{workspace.name}-diff-agy.json").read_text()
    )
    assert frozen.identity in json.dumps(saved)


@pytest.mark.parametrize("into", ["live workspace", "frozen copy"])
def test_agy_writing_during_a_frozen_review_is_refused(monkeypatch, tmp_path, capsys, into):
    """A write into the copy could plant a line the quote check then accepts."""
    workspace = _worker(monkeypatch, tmp_path, "codex")
    (workspace / "README.md").write_text("frozen\n")
    candidate.freeze(workspace, workspace.name)

    def reviewer(argv, **options):
        target = workspace if into == "live workspace" else Path(options["cwd"])
        (target / "planted.txt").write_text("written by the reviewer\n")
        return Reviewer()(argv, **options)

    monkeypatch.setattr(cli, "owned_reviewer_runner", reviewer)
    assert _review(workspace, "codex-to-agy", "diff", "--candidate") == 1
    assert "reviewer changed the worktree" in capsys.readouterr().out
    reviews = workspace / ".git/slopmeister-config/reviews"
    assert not (reviews / f"{workspace.name}-diff-agy.json").exists()


def test_unknown_reviewer_is_refused_with_the_nine_pairs(capsys):
    with pytest.raises(SystemExit) as stop:
        cli.main(["review", "--direction", "claude-to-gemini", "--mode", "plan", "--prompt", "x"])
    assert stop.value.code == 2
    error = capsys.readouterr().err
    assert len(ReviewDirection) == 9 and all(item.value in error for item in ReviewDirection)


def test_agy_diff_review_refuses_a_guide(monkeypatch, tmp_path, capsys):
    workspace = _worker(monkeypatch, tmp_path, "codex")
    stand_in = Reviewer()
    monkeypatch.setattr(cli, "owned_reviewer_runner", stand_in)
    guide = tmp_path / "guide.md"
    guide.write_text("### Scenario basic: Read\nRead README.md.\n")
    assert _review(workspace, "codex-to-agy", "diff", "--guide", str(guide)) == 1
    assert "agy reviews read-only and runs no guide" in capsys.readouterr().out
    assert not stand_in.argv


def test_paid_credits_in_agy_settings_refuse_before_any_start(monkeypatch, tmp_path, capsys):
    workspace = _worker(monkeypatch, tmp_path, "claude")
    settings = native.store(Path.home()) / "settings.json"
    settings.parent.mkdir(parents=True)
    settings.write_text(json.dumps({"useG1Credits": True}))
    stand_in = Reviewer()
    monkeypatch.setattr(cli, "owned_reviewer_runner", stand_in)
    assert _review(workspace, "claude-to-agy") == 1
    assert "useG1Credits" in capsys.readouterr().out and not stand_in.argv


def test_terminating_a_plan_review_stops_the_agy_reviewer_group(monkeypatch, tmp_path):
    """Bug: an ended plan review left its reviewer, which runs in its own session, behind."""
    workspace = _worker(monkeypatch, tmp_path, "claude")
    bin_dir = tmp_path / "bin"
    bin_dir.mkdir()
    agy = bin_dir / "agy"
    agy.write_text('#!/bin/sh\nsleep 60 & echo $! > "$HOME/agy.child"\nwait\n')
    agy.chmod(0o755)
    env = {**os.environ, "PATH": f"{bin_dir}:/usr/bin:/bin", "PYTHONPATH": str(REPO)}
    argv = [sys.executable, "-m", "slopmeister", "review", "review", "--direction",
            "claude-to-agy", "--mode", "plan", "--cwd", ".", "--prompt", "Review."]  # fmt: skip
    lead = subprocess.Popen(argv, cwd=workspace, env=env)
    child = Path.home() / "agy.child"
    deadline = time.monotonic() + 20
    while not (child.exists() and child.read_text().strip()) and time.monotonic() < deadline:
        time.sleep(0.1)
    lead.send_signal(signal.SIGTERM)
    assert lead.wait(timeout=20) == 128 + signal.SIGTERM
    assert ownership.identity(int(child.read_text())) is None
