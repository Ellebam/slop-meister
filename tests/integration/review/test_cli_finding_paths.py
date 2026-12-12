"""A finding location is judged on its own, so one bad location never costs the round."""

import json

from slopmeister.review import cli
from slopmeister.review.run import CommandResult
from tests.integration.review.test_cli import _args, _ready
from tests.support.review_helpers import CLEAN_LENS, finding


def test_in_repo_dot_segment_path_is_normalized_and_kept(monkeypatch, tmp_path, capsys):
    """Escaping bug: one finding at docs/../README.md refused the whole round as invalid JSON."""
    workspace = _ready(monkeypatch, tmp_path)
    dotted = finding("docs/../README.md", 1, "MUST-FIX", "scratch")
    dotted["evidence"] = [{"path": "README.md", "quote": "scratch"}]
    payload = json.dumps({"findings": [dotted], "security_lens": CLEAN_LENS})
    monkeypatch.setattr(cli, "owned_reviewer_runner", lambda *a, **k: CommandResult(0, payload))

    assert cli.main(_args(workspace)) == 1
    gate = capsys.readouterr().out
    assert "**Status:** MUST_FIX" in gate and "| MUST-FIX |" in gate
    assert "- README.md:1" in gate and ".." not in gate
    assert (workspace / ".git/slopmeister-config/reviews/cli-task-plan.json").exists()


def test_escaping_finding_path_is_withheld_and_the_rest_kept(monkeypatch, tmp_path, capsys):
    """Only the finding that points outside the repository is set aside, by name and reason."""
    workspace = _ready(monkeypatch, tmp_path)
    kept = finding("README.md", 1, "MUST-FIX", "scratch")
    kept["title"] = "Kept finding"
    escaping = finding("../outside.md", 2, "SHOULD-FIX", "scratch")
    escaping["evidence"] = [{"path": "README.md", "quote": "scratch"}]
    escaping["title"] = "Escaping finding"
    payload = json.dumps({"findings": [kept, escaping], "security_lens": CLEAN_LENS})
    monkeypatch.setattr(cli, "owned_reviewer_runner", lambda *a, **k: CommandResult(0, payload))

    assert cli.main(_args(workspace)) == 1
    gate = capsys.readouterr().out
    assert "**Status:** MUST_FIX" in gate and "Kept finding" in gate
    assert "Escaping finding" not in gate and gate.count("| MUST-FIX |") == 1
    assert "**Withheld:** 1 finding: ../outside.md:2 (file is outside the review root)" in gate
    assert (workspace / ".git/slopmeister-config/reviews/cli-task-plan.json").exists()
