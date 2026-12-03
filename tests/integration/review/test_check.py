"""The diff check reviews and tests the snapshot commit or candidate in its own clean checkout."""

import fcntl
import json
import os
from pathlib import Path
import shutil
import signal
import stat
import uuid

import pytest

from slopmeister.review import check, cli
from slopmeister.review.schema import CrossToolReviewError
from slopmeister.session import launch_identity
from slopmeister.spine import candidate
from tests.support.repos import git, scratch_repo
from tests.support.review_helpers import Checker, answer

GUIDE = "### Scenario basic: Read the subject\nRun `cat README.md`, expect its text.\n"


@pytest.fixture
def workspace(tmp_path, monkeypatch):
    repo = scratch_repo(tmp_path / "check-task")
    monkeypatch.chdir(repo)
    session = str(uuid.uuid4())
    monkeypatch.setenv("CODEX_THREAD_ID", session)
    launch_identity.write(repo, (repo.name, "codex", session))
    (tmp_path / "guide.md").write_text(GUIDE)
    return repo


def run(workspace, checker, monkeypatch, *extra):
    monkeypatch.setattr(check, "owned_reviewer_runner", checker)
    guide = str(workspace.parent / "guide.md")
    return cli.main(
        ["review", "--direction", "codex-to-claude", "--mode", "diff", "--cwd", str(workspace),
         "--prompt", "Review.", "--guide", guide, *extra]
    )  # fmt: skip


def runs(tmp_path):
    return sorted((tmp_path / "state/slopmeister/checks").glob("run-*"))


def released(root: Path) -> bool:
    """The run's owner record names the workspace and no process holds its lock anymore."""
    with (root / "owner").open() as record:
        fcntl.flock(record, fcntl.LOCK_EX | fcntl.LOCK_NB)
        return bool(record.read())


def test_commit_check_tests_a_clean_copy_and_keeps_only_evidence(
    workspace, tmp_path, monkeypatch, capsys
):
    commit = git(workspace, "rev-parse", "HEAD").strip()
    usage = {"input_tokens": 5, "output_tokens": 7}
    envelope = {"type": "result", "is_error": False, "result": answer(), "usage": usage}
    checker = Checker(output=json.dumps(envelope))
    assert run(workspace, checker, monkeypatch) == 0
    cwd, names, prompt = checker.seen[0]
    assert cwd != workspace and cwd.name == "checkout" and ".slopmeister-config" not in names
    assert "Scenario IDs: basic." in prompt and str(cwd.parent / "guide.md") in prompt
    gate = capsys.readouterr().out
    assert "**Status:** CLEAN_ADVISORY" in gate and "- basic: pass" in gate
    assert f"**Tested:** commit {commit}" in gate
    [root] = runs(tmp_path)
    assert not (root / "checkout").exists() and (root / "evidence/basic.out").is_file()
    assert stat.S_IMODE(root.stat().st_mode) == 0o700
    assert (root / "owner").read_text() == str(workspace.resolve()) and released(root)
    [saved] = (workspace / ".git/slopmeister-config/reviews").glob("*-diff.json")
    value = json.loads(saved.read_text())
    assert value["usage"] == usage and isinstance(value["elapsed_seconds"], float)
    assert run(workspace, checker, monkeypatch) == 0 and len(checker.seen) == 1


def test_failed_or_unproven_scenario_makes_the_gate_not_clean(
    workspace, tmp_path, monkeypatch, capsys
):
    assert run(workspace, Checker(output=answer(quote="invented")), monkeypatch) == 1
    gate = capsys.readouterr().out
    assert "**Status:** TEST_INCOMPLETE" in gate and "evidence not verified" in gate
    assert not (runs(tmp_path)[0] / "checkout").exists()


@pytest.mark.parametrize("number", [signal.SIGTERM, signal.SIGHUP])
def test_ended_check_removes_its_checkout_and_exits_with_the_signal(
    workspace, tmp_path, monkeypatch, number
):
    """Bug: a session that ended the check by signal left its checkout behind for good."""
    previous = signal.getsignal(number)

    def ended(argv, **options):
        os.kill(os.getpid(), number)
        raise AssertionError("the signal did not end the check")

    with pytest.raises(SystemExit) as stop:
        run(workspace, ended, monkeypatch)
    assert stop.value.code == 128 + number and signal.getsignal(number) is previous
    [root] = runs(tmp_path)
    assert not (root / "checkout").exists() and released(root)


def test_uncommitted_change_is_refused_before_any_run(workspace, tmp_path, monkeypatch, capsys):
    (workspace / "README.md").write_text("edited\n")
    checker = Checker()
    assert run(workspace, checker, monkeypatch) == 1
    assert "worktree has uncommitted changes" in capsys.readouterr().out
    assert not checker.seen and not runs(tmp_path)


def test_diff_without_guide_names_the_flag_but_still_replays(workspace, monkeypatch, capsys):
    """A session on an older procedure learns the new input and still replays its saved result."""
    args = ["review", "--direction", "codex-to-claude", "--mode", "diff", "--cwd", str(workspace),
            "--prompt", "Review."]  # fmt: skip
    checker = Checker()
    monkeypatch.setattr(check, "owned_reviewer_runner", checker)
    assert cli.main(args) == 1
    assert "--mode diff needs --guide" in capsys.readouterr().out and not checker.seen
    assert run(workspace, checker, monkeypatch) == 0
    gate = capsys.readouterr().out
    assert cli.main(args) == 0 and len(checker.seen) == 1
    assert capsys.readouterr().out == gate
    plan = [*args[:4], "plan", *args[5:], "--guide", "/absent"]
    assert cli.main(plan) == 1
    assert "apply to --mode diff only" in capsys.readouterr().out


def test_checker_may_add_files_but_never_change_tested_ones(workspace, monkeypatch, capsys):
    added = Checker(act=lambda cwd: (cwd / "fixture.tmp").write_text("scenario output"))
    assert run(workspace, added, monkeypatch) == 0
    capsys.readouterr()
    shutil.rmtree(Path(git(workspace, "rev-parse", "--git-common-dir").strip()).resolve()
                  / "slopmeister-config/reviews")  # fmt: skip
    edited = Checker(act=lambda cwd: (cwd / "README.md").write_text("changed by the checker\n"))
    assert run(workspace, edited, monkeypatch) == 1
    assert "the checker changed the tested files" in capsys.readouterr().out


def test_candidate_check_tests_the_frozen_tree(workspace, tmp_path, monkeypatch, capsys):
    (workspace / "new.txt").write_text("candidate only\n")
    frozen = candidate.freeze(workspace, workspace.name)
    checker = Checker()
    assert run(workspace, checker, monkeypatch, "--candidate") == 0
    cwd, names, prompt = checker.seen[0]
    assert "new.txt" in names and frozen.base in prompt
    assert f"**Tested:** candidate tree {frozen.tree}" in capsys.readouterr().out
    assert not (runs(tmp_path)[0] / "checkout").exists()


def test_unverified_reviewer_stop_keeps_checkout_and_reports_it(
    workspace, tmp_path, monkeypatch, capsys
):
    def hang(argv, **options):
        raise CrossToolReviewError("reviewer timed out", category="TIMEOUT", process_stopped=False)

    assert run(workspace, hang, monkeypatch) == 1
    [root] = runs(tmp_path)
    assert (root / "checkout/README.md").is_file() and released(root)
    assert "reviewer stop unverified" in capsys.readouterr().err


def test_readonly_cache_is_removed_and_outside_files_survive(workspace, tmp_path, monkeypatch):
    outside = tmp_path / "outside.txt"
    outside.write_text("unrelated bytes")
    outside.chmod(0o444)

    def cache(cwd):
        module = cwd / "tmp/go-mod/module"
        module.mkdir(parents=True)
        (module / "module.go").write_text("readonly module")
        (module / "outside-link").symlink_to(outside)
        (module / "module.go").chmod(0o444)
        for path in (module, module.parent):
            path.chmod(0o555)

    assert run(workspace, Checker(act=cache), monkeypatch) == 0
    assert not (runs(tmp_path)[0] / "checkout").exists()
    assert outside.read_text() == "unrelated bytes"
    assert stat.S_IMODE(outside.stat().st_mode) == 0o444


def test_checkout_symlink_is_never_followed_by_cleanup(workspace, tmp_path, monkeypatch, capsys):
    def replace(cwd):
        (cwd.parent / "evidence/kept.txt").write_text("retained proof")
        shutil.move(cwd, cwd.parent / "moved")
        cwd.symlink_to(cwd.parent / "evidence", target_is_directory=True)

    monkeypatch.setattr(check.Check, "verify", lambda self: None)
    assert run(workspace, Checker(act=replace), monkeypatch) == 1
    [root] = runs(tmp_path)
    assert (root / "evidence/kept.txt").read_text() == "retained proof"
    assert "checkout is a symlink, not removed" in capsys.readouterr().out


def test_checker_writing_into_the_worker_checkout_is_refused(workspace, monkeypatch, capsys):
    """The checker works in its own copy, the guard still watches the worker's live tree."""
    intruder = Checker(act=lambda cwd: (workspace / "intruder.txt").write_text("x\n"))
    assert run(workspace, intruder, monkeypatch) == 1
    assert "reviewer changed the worktree" in capsys.readouterr().out


def test_clone_keeps_the_worker_view_of_its_upstream(workspace, monkeypatch):
    """A prompt that diffs against origin/main must compare the same commits as the worker."""
    git(workspace, "checkout", "-qb", "upstream")
    (workspace / "upstream.txt").write_text("upstream\n")
    git(workspace, "add", "upstream.txt")
    git(workspace, "commit", "-qm", "Upstream")
    upstream = git(workspace, "rev-parse", "HEAD").strip()
    git(workspace, "checkout", "-q", "main")
    git(workspace, "branch", "-qD", "upstream")
    git(workspace, "update-ref", "refs/remotes/origin/main", upstream)
    seen = []
    checker = Checker(act=lambda cwd: seen.append(git(cwd, "rev-parse", "origin/main").strip()))
    assert run(workspace, checker, monkeypatch) == 0
    assert seen == [upstream]
