"""Per-delivery review round limits, escalation refusal, board-answer unlock and round-2 prompt."""

from __future__ import annotations

import json
from pathlib import Path
import uuid

import pytest

from slopmeister.review import cli
from slopmeister.review.prompt import ReviewTarget, build_review_prompt
from slopmeister.review.schema import (
    CrossToolReviewError,
    ReviewResult,
    Scenario,
    SecurityLens,
    parse_review_json,
)
from slopmeister.session import launch_identity
from slopmeister.spine import candidate
from tests.support.repos import git, scratch_repo
from tests.support.review_helpers import CLEAN_LENS, finding

CLEAN = ReviewResult((), SecurityLens(None, ("secrets",), "Nothing found."))


def _setup_identity(monkeypatch, workspace: Path, tool: str = "codex") -> None:
    monkeypatch.chdir(workspace)
    session = str(uuid.uuid4())
    monkeypatch.setenv("CODEX_THREAD_ID", session)
    monkeypatch.setenv("SLOPMEISTER_SESSION_WORKSPACE", str(workspace))
    launch_identity.write(workspace, (workspace.name, tool, session))


def _workspace(monkeypatch, tmp_path: Path, name: str = "rounds-task", tool: str = "codex") -> Path:
    workspace = scratch_repo(tmp_path / name)
    _setup_identity(monkeypatch, workspace, tool)
    return workspace


def _with_origin(monkeypatch, tmp_path: Path, name: str = "delivery-task") -> tuple[Path, Path]:
    origin = scratch_repo(tmp_path / "origin")
    repo = tmp_path / "main-repo"
    git(tmp_path, "clone", "-q", str(origin), str(repo))
    workspace = tmp_path / name
    git(repo, "worktree", "add", "-q", "-b", name, str(workspace))
    _setup_identity(monkeypatch, workspace)
    return origin, workspace


def _commit(repo: Path, filename: str, content: str, message: str) -> str:
    (repo / filename).write_text(content)
    git(repo, "add", filename)
    git(repo, "commit", "-qm", message)
    return git(repo, "rev-parse", "HEAD").strip()


def _merge_to_origin(origin: Path, workspace: Path, branch: str = "d1") -> None:
    head = git(workspace, "rev-parse", "HEAD").strip()
    git(origin, "fetch", "-q", str(workspace), f"{head}:refs/heads/{branch}")
    git(origin, "merge", "-q", "--no-edit", branch)
    git(workspace, "fetch", "-q", "origin", "main")


def _result(*severities: str, title: str = "Secret finding title") -> ReviewResult:
    findings = []
    for index, severity in enumerate(severities, 1):
        item = finding("README.md", index, severity, "scratch")
        item["title"] = f"{title} {index}"
        item["failure"] = f"Secret failure detail {index}"
        findings.append(item)
    return parse_review_json(json.dumps({"findings": findings, "security_lens": CLEAN_LENS}))


def _guide(tmp_path: Path) -> Path:
    path = tmp_path / "guide.md"
    path.write_text("### Scenario basic: Check\nRead README.md.\n")
    return path


def _review(
    workspace: Path, mode: str = "plan", direction: str = "codex-to-claude", *extra: str
) -> int:
    return cli.main(
        [
            "review",
            "--direction",
            direction,
            "--mode",
            mode,
            "--cwd",
            str(workspace),
            "--prompt",
            "Review.",
            *extra,
        ]
    )


def _replace(workspace: Path, mode: str = "plan", *extra: str) -> int:
    return cli.main(["replace", "--mode", mode, "--cwd", str(workspace), *extra])


def _diff_clean() -> ReviewResult:
    return ReviewResult(
        (),
        SecurityLens(None, ("secrets",), "Nothing found."),
        scenarios=(Scenario("basic", "pass", "", (("README.md", "scratch"),)),),
    )


def test_round_three_refuses_without_board_answer_and_opens_with_one(monkeypatch, tmp_path, capsys):
    workspace = _workspace(monkeypatch, tmp_path)
    results = iter(
        [
            _result("MUST-FIX", "SHOULD-FIX", title="Sensitive title one"),
            _result("MUST-FIX", title="Sensitive title two"),
            CLEAN,
        ]
    )
    monkeypatch.setattr(cli, "run_review", lambda *a, **k: next(results))

    assert _review(workspace) == 1 and _replace(workspace) == 0 and _review(workspace) == 1
    capsys.readouterr()
    assert _replace(workspace) == 1
    refusal = capsys.readouterr().out
    assert "round 3" in refusal
    assert "Round 1: MUST_FIX (1 MUST-FIX, 1 SHOULD-FIX)" in refusal
    assert "Round 2: MUST_FIX (1 MUST-FIX, 0 SHOULD-FIX)" in refusal
    assert "One more review round" in refusal
    assert "Abandon this attempt and restart the task" in refusal
    assert "Sensitive title" not in refusal and "Secret failure detail" not in refusal
    assert "README.md" not in refusal
    reviews = workspace / ".git/slopmeister-config/reviews"
    assert (reviews / "rounds-task-plan.json").is_file()
    assert (reviews / "rounds-task-plan.round-1.json").is_file()

    assert _replace(workspace, "plan", "--board-answer", "3174") == 0
    assert (
        json.loads((reviews / "rounds-task-plan.round-2.json").read_text())["board_answer"] == 3174
    )
    assert _review(workspace) == 0


def test_round_four_refuses_reused_board_answer_and_opens_with_fresh_number(
    monkeypatch, tmp_path, capsys
):
    workspace = _workspace(monkeypatch, tmp_path)
    monkeypatch.setattr(cli, "run_review", lambda *a, **k: CLEAN)

    assert _review(workspace) == 0 and _replace(workspace) == 0 and _review(workspace) == 0
    assert _replace(workspace, "plan", "--board-answer", "3174") == 0 and _review(workspace) == 0
    capsys.readouterr()
    assert _replace(workspace) == 1
    refusal = capsys.readouterr().out
    assert "round 4" in refusal and "Round 3: CLEAN_ADVISORY (0 MUST-FIX, 0 SHOULD-FIX)" in refusal
    assert _replace(workspace, "plan", "--board-answer", "3174") == 1
    assert "3174" in capsys.readouterr().out
    assert _replace(workspace, "plan", "--board-answer", "3175") == 0


def test_plan_rounds_do_not_consume_diff_rounds(monkeypatch, tmp_path):
    workspace = _workspace(monkeypatch, tmp_path)
    guide = _guide(tmp_path)
    monkeypatch.setattr(cli, "run_review", lambda *a, **k: _diff_clean())

    assert _review(workspace) == 0 and _replace(workspace) == 0 and _review(workspace) == 0
    assert _replace(workspace) == 1
    assert _review(workspace, "diff", "codex-to-claude", "--guide", str(guide)) == 0
    assert _replace(workspace, "diff") == 0
    assert _review(workspace, "diff", "codex-to-claude", "--guide", str(guide)) == 0
    assert _replace(workspace, "diff") == 1


def test_agy_reviewer_keeps_its_own_round_count(monkeypatch, tmp_path, capsys):
    workspace = _workspace(monkeypatch, tmp_path)
    guide = _guide(tmp_path)
    monkeypatch.setattr(cli, "run_review", lambda *a, **k: _diff_clean())

    assert _review(workspace, "diff", "codex-to-claude", "--guide", str(guide)) == 0
    assert _replace(workspace, "diff") == 0
    assert _review(workspace, "diff", "codex-to-claude", "--guide", str(guide)) == 0
    assert _replace(workspace, "diff") == 1

    assert _review(workspace, "diff", "codex-to-agy") == 0
    assert _replace(workspace, "diff", "--direction", "codex-to-agy") == 0
    assert _review(workspace, "diff", "codex-to-agy") == 0
    capsys.readouterr()
    assert _replace(workspace, "diff", "--direction", "codex-to-agy") == 1
    assert "diff / agy" in capsys.readouterr().out


def test_replay_and_failed_run_do_not_consume_a_round(monkeypatch, tmp_path):
    workspace = _workspace(monkeypatch, tmp_path)
    calls = 0

    def runner(*a, **k):
        nonlocal calls
        calls += 1
        if calls == 2:
            raise CrossToolReviewError("transient failure", category="EXECUTION_FAILURE")
        return CLEAN

    monkeypatch.setattr(cli, "run_review", runner)
    assert _review(workspace) == 0 and _review(workspace) == 0 and _review(workspace) == 0
    assert calls == 1
    assert _replace(workspace) == 0 and _review(workspace) == 1 and _review(workspace) == 0
    assert calls == 3


def test_new_delivery_after_merge_resets_plan_and_diff_to_round_one(monkeypatch, tmp_path, capsys):
    origin, workspace = _with_origin(monkeypatch, tmp_path)
    guide = _guide(tmp_path)
    seen: list[int] = []
    monkeypatch.setattr(
        cli, "run_review", lambda _d, target, **k: seen.append(target.round_number) or _diff_clean()
    )

    # Delivery 1: two plan rounds on base, then one active diff round on commit C1.
    assert _review(workspace) == 0 and _replace(workspace) == 0 and _review(workspace) == 0
    _commit(workspace, "a.txt", "one\n", "Delivery one")
    assert _review(workspace, "diff", "codex-to-claude", "--guide", str(guide)) == 0
    assert seen == [1, 2, 1]

    # An unrelated commit on origin/main merged into the branch does not reset rounds.
    _commit(origin, "other.txt", "other\n", "Unrelated")
    git(workspace, "fetch", "-q", "origin", "main")
    git(workspace, "merge", "-q", "--no-edit", "origin/main")
    assert _replace(workspace) == 1

    # Merging delivery 1 into origin/main resets plan even while diff is still active.
    _merge_to_origin(origin, workspace)
    assert _replace(workspace) == 0 and _review(workspace) == 0 and seen[-1] == 1
    assert _replace(workspace) == 0 and _review(workspace) == 0 and seen[-1] == 2
    assert _replace(workspace) == 1 and _replace(workspace, "diff") == 0

    # Delivery 2 diff starts at round 1, gets round 2, then refuses round 3 with only delivery 2.
    _commit(workspace, "b.txt", "two\n", "Delivery two")
    assert _review(workspace, "diff", "codex-to-claude", "--guide", str(guide)) == 0
    assert seen[-1] == 1 and _replace(workspace, "diff") == 0
    _commit(workspace, "b.txt", "two fix\n", "Delivery two fix")
    assert (
        _review(workspace, "diff", "codex-to-claude", "--guide", str(guide)) == 0 and seen[-1] == 2
    )
    capsys.readouterr()
    assert _replace(workspace, "diff") == 1
    refusal = capsys.readouterr().out
    assert "Round 1:" in refusal and "Round 2:" in refusal and "Round 3:" not in refusal


def test_candidate_and_on_default_diff_never_look_landed(monkeypatch, tmp_path):
    _, workspace = _with_origin(monkeypatch, tmp_path, "candidate-task")
    guide = _guide(tmp_path)
    monkeypatch.setattr(cli, "run_review", lambda *a, **k: _diff_clean())

    # Plain diff review on HEAD already on origin/main must not store head and falsely look landed.
    assert _review(workspace, "diff", "codex-to-agy") == 0
    assert _replace(workspace, "diff", "--direction", "codex-to-agy") == 0
    assert _review(workspace, "diff", "codex-to-agy") == 0
    assert _replace(workspace, "diff", "--direction", "codex-to-agy") == 1

    # Frozen candidate on a base already on origin/main must also refuse round 3.
    (workspace / "README.md").write_text("draft one\n")
    candidate.freeze(workspace, workspace.name)
    assert _review(workspace, "diff", "codex-to-claude", "--candidate", "--guide", str(guide)) == 0
    assert _replace(workspace, "diff") == 0
    (workspace / "README.md").write_text("draft two\n")
    candidate.freeze(workspace, workspace.name)
    assert _review(workspace, "diff", "codex-to-claude", "--candidate", "--guide", str(guide)) == 0
    assert _replace(workspace, "diff") == 1


def test_round_two_prompt_narrows_scope_while_round_one_is_unchanged(monkeypatch, tmp_path):
    workspace = _workspace(monkeypatch, tmp_path)
    prompts: list[str] = []
    monkeypatch.setattr(
        cli,
        "run_review",
        lambda _d, target, **k: prompts.append(build_review_prompt(target)) or CLEAN,
    )
    assert _review(workspace) == 0 and _replace(workspace) == 0 and _review(workspace) == 0
    assert prompts[0] == build_review_prompt(ReviewTarget("Review.", str(workspace)))
    assert "This is review round 2." in prompts[1]
    assert "Limit your review to the fix from the previous round" in prompts[1]
    assert "real harm in normal use or a real security hole" in prompts[1]
    assert "unmet acceptance criterion" not in prompts[1]


@pytest.mark.parametrize("bad", ["0", "-1", "abc"])
def test_replace_rejects_invalid_board_answer(monkeypatch, tmp_path, bad):
    workspace = _workspace(monkeypatch, tmp_path)
    with pytest.raises(SystemExit) as stop:
        _replace(workspace, "plan", "--board-answer", bad)
    assert stop.value.code == 2


def test_replace_fails_closed_on_unsafe_archive(monkeypatch, tmp_path):
    workspace = _workspace(monkeypatch, tmp_path)
    monkeypatch.setattr(cli, "run_review", lambda *a, **k: CLEAN)
    assert _review(workspace) == 0 and _replace(workspace) == 0 and _review(workspace) == 0
    archive = workspace / ".git/slopmeister-config/reviews/rounds-task-plan.round-1.json"
    original = archive.read_text()
    archive.write_text(json.dumps(json.loads(original) | {"board_answer": 0}))
    assert _replace(workspace) == 1
    archive.write_text(original)
    archive.chmod(0o644)
    assert _replace(workspace) == 1
    assert (workspace / ".git/slopmeister-config/reviews/rounds-task-plan.json").is_file()


def test_failed_board_answer_write_keeps_active_and_retries_cleanly(monkeypatch, tmp_path):
    """A write failure before rename must not open round 3; a crash before rename retries once."""
    from slopmeister.review import state

    workspace = _workspace(monkeypatch, tmp_path)
    monkeypatch.setattr(cli, "run_review", lambda *a, **k: CLEAN)
    assert _review(workspace) == 0 and _replace(workspace) == 0 and _review(workspace) == 0
    reviews = workspace / ".git/slopmeister-config/reviews"
    active, archive = reviews / "rounds-task-plan.json", reviews / "rounds-task-plan.round-2.json"

    monkeypatch.setattr(
        state, "save_result", lambda *a, **k: (_ for _ in ()).throw(OSError("full"))
    )
    assert _replace(workspace, "plan", "--board-answer", "3174") == 1
    assert active.is_file() and not archive.exists()
    monkeypatch.undo()
    monkeypatch.setattr(cli, "run_review", lambda *a, **k: CLEAN)
    _setup_identity(monkeypatch, workspace)

    # Simulate crash after save_result wrote board_answer to active, before os.rename.
    saved = json.loads(active.read_text())
    active.write_text(json.dumps(saved | {"board_answer": 3174}))
    assert _replace(workspace, "plan", "--board-answer", "3174") == 0
    assert not active.exists() and json.loads(archive.read_text())["board_answer"] == 3174
    assert _review(workspace) == 0
    assert _replace(workspace, "plan", "--board-answer", "3174") == 1


def test_same_commit_plan_rounds_reset_after_diff_lands(monkeypatch, tmp_path):
    origin, workspace = _with_origin(monkeypatch, tmp_path, "same-commit-task")
    guide = _guide(tmp_path)
    monkeypatch.setattr(cli, "run_review", lambda *a, **k: _diff_clean())

    _commit(workspace, "a.txt", "one\n", "Delivery one")
    assert _review(workspace) == 0 and _replace(workspace) == 0 and _review(workspace) == 0
    assert _review(workspace, "diff", "codex-to-claude", "--guide", str(guide)) == 0
    _merge_to_origin(origin, workspace)
    assert _replace(workspace) == 0 and _review(workspace) == 0
    assert _replace(workspace) == 0 and _review(workspace) == 0
    assert _replace(workspace) == 1
