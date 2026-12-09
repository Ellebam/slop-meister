"""Migrated cross-tool review regressions."""

from __future__ import annotations

import json
from pathlib import Path
import subprocess
import sys

import pytest

from slopmeister import paths
from slopmeister.review.prompt import ReviewTarget
import slopmeister.review.run as review_run
from slopmeister.review.run import (
    run_review,
)
from slopmeister.review.schema import (
    CrossToolReviewError,
    ReviewDirection,
)
from tests.support.review_helpers import (
    CLEAN_REVIEW_JSON,
    VALID_REVIEW_JSON,
    FakeReviewRuntime,
    env_with_scrubbed_api_keys,
)

USAGE = {
    "input_tokens": 12,
    "cache_creation_input_tokens": 3400,
    "cache_read_input_tokens": 56000,
    "output_tokens": 789,
}


def test_run_review_never_calls_live_model_in_tests():
    fake = FakeReviewRuntime()
    fake.set_review_output(CLEAN_REVIEW_JSON)
    run_review(
        ReviewDirection.CODEX_TO_CLAUDE,
        ReviewTarget(prompt="Review.", cwd="."),
        runner=fake,
        env={"OPENAI_API_KEY": "sk-openai-test-key-1234567890abcdef"},
    )
    review_commands = [cmd for cmd in fake.commands if cmd[0] in {"codex", "claude"}]
    assert review_commands == fake.commands
    assert review_commands[0][0] == "claude"
    assert "OPENAI_API_KEY" not in fake.envs[0]
    assert "ANTHROPIC_API_KEY" not in fake.envs[0]


@pytest.mark.parametrize("direction", list(ReviewDirection))
def test_all_review_children_receive_exact_seven_key_projection(direction: ReviewDirection):
    fake = FakeReviewRuntime()
    parent, expected = env_with_scrubbed_api_keys()
    run_review(
        direction,
        ReviewTarget(prompt="Review named paths.", cwd="."),
        runner=fake,
        env={**parent, "CROSS_TOOL_REVIEW_TIMEOUT_SECONDS": "17"},
    )

    assert fake.envs == [expected]


def test_claude_reviewer_runs_on_the_account_selected_in_orca(tmp_path):
    """Bug: a Codex worker's review starts Claude on the default login, not the selected one."""
    account = tmp_path / "account"
    account.mkdir()
    parent, expected = env_with_scrubbed_api_keys()
    # A Codex worker's environment carries no Orca pointer and no Claude store.
    parent["HOME"] = expected["HOME"] = str(tmp_path)
    selection = paths.claude_selection(tmp_path, parent)
    selection.parent.mkdir(parents=True)
    selection.write_text(f"{account}\n")
    fake = FakeReviewRuntime()
    target = ReviewTarget(prompt="Review.", cwd=".")
    run_review(ReviewDirection.CODEX_TO_CLAUDE, target, runner=fake, env=parent)
    run_review(ReviewDirection.CLAUDE_TO_CODEX, target, runner=fake, env=parent)
    marked = {"CLAUDE_CONFIG_DIR": str(account), "ORCA_CLAUDE_INJECTED_CONFIG_DIR": str(account)}
    assert fake.envs == [expected | marked, expected]

    selection.write_text(f"{tmp_path / 'gone'}\n")
    with pytest.raises(CrossToolReviewError, match="not an existing directory") as raised:
        run_review(ReviewDirection.CODEX_TO_CLAUDE, target, runner=FakeReviewRuntime(), env=parent)
    assert raised.value.category == "START_PRECONDITION"


def test_codex_reviewer_runs_on_the_store_its_session_carries():
    """Bug: the projection dropped CODEX_HOME, so the reviewer used the default Codex login."""
    parent, expected = env_with_scrubbed_api_keys()
    parent["CODEX_HOME"] = "/Users/tester/codex-store"
    fake = FakeReviewRuntime()
    target = ReviewTarget(prompt="Review.", cwd=".")
    run_review(ReviewDirection.CLAUDE_TO_CODEX, target, runner=fake, env=parent)
    assert fake.envs == [expected | {"CODEX_HOME": "/Users/tester/codex-store"}]


# macOS reads the selection only from Application Support.
MAC_SKIP = pytest.mark.skipif(sys.platform == "darwin", reason="macOS ignores XDG_CONFIG_HOME")


def _own_selection(home, parent, source, other):
    """A selection file the parent reads instead of the default, which names `other`."""
    default = paths.claude_selection(home, parent)
    default.parent.mkdir(parents=True)
    default.write_text(f"{other}\n")
    if source in ("pointer", "relative"):
        # A relative override is relative to the folder the parent runs in, `home` here.
        parent["ORCA_CLAUDE_PROFILE_POINTER"] = (
            "pointer" if source == "relative" else str(home / "pointer")
        )
        return home / "pointer"
    parent["XDG_CONFIG_HOME"] = str(home / "xdg")
    selection = paths.claude_selection(home, parent)
    selection.parent.mkdir(parents=True)
    return selection


@pytest.mark.parametrize("source", ["pointer", "relative", pytest.param("xdg", marks=MAC_SKIP)])
def test_a_start_inside_the_claude_reviewer_reads_the_parents_selection(
    tmp_path, monkeypatch, source
):
    """Bug: the projection dropped the selection file, so a nested start chose another account."""
    chosen, other = tmp_path / "chosen", tmp_path / "other"
    chosen.mkdir()
    other.mkdir()
    # The review reads this checkout, while the parent runs in its own folder.
    target = ReviewTarget(prompt="Review.", cwd=str(Path.cwd()))
    monkeypatch.chdir(tmp_path)
    parent, _ = env_with_scrubbed_api_keys()
    parent["HOME"] = str(tmp_path)
    selection = _own_selection(tmp_path, parent, source, other)
    selection.write_text(f"{chosen}\n")
    fake = FakeReviewRuntime()
    run_review(ReviewDirection.CODEX_TO_CLAUDE, target, runner=fake, env=parent)
    (child,) = fake.envs
    assert child["CLAUDE_CONFIG_DIR"] == str(chosen)
    # A start inside the reviewer runs in the review's folder, not in the parent's.
    monkeypatch.chdir(other)
    assert paths.claude_store(tmp_path, env=child) == (chosen, True)
    monkeypatch.chdir(tmp_path)

    selection.write_text(f"{tmp_path / 'gone'}\n")
    with pytest.raises(CrossToolReviewError, match="not an existing directory") as raised:
        run_review(ReviewDirection.CODEX_TO_CLAUDE, target, runner=FakeReviewRuntime(), env=parent)
    assert raised.value.category == "START_PRECONDITION"


def test_a_start_inside_the_claude_reviewer_restores_the_terminals_own_store(tmp_path):
    """Bug: the reviewer dropped the terminal's own store, so System default fell to ~/.claude."""
    chosen, own = tmp_path / "chosen", tmp_path / "own"
    chosen.mkdir()
    own.mkdir()
    parent, _ = env_with_scrubbed_api_keys()
    parent |= {"HOME": str(tmp_path), "ORCA_CLAUDE_USER_CONFIG_DIR": str(own)}
    parent |= dict.fromkeys(paths.CLAUDE_ACCOUNT_KEYS, str(chosen))
    selection = paths.claude_selection(tmp_path, parent)
    selection.parent.mkdir(parents=True)
    selection.write_text(f"{chosen}\n")
    fake = FakeReviewRuntime()
    run_review(
        ReviewDirection.CODEX_TO_CLAUDE,
        ReviewTarget(prompt="Review.", cwd="."),
        runner=fake,
        env=parent,
    )
    (child,) = fake.envs
    selection.write_text("")
    assert paths.claude_store(tmp_path, env=child) == paths.claude_store(tmp_path, env=parent)
    assert paths.claude_store(tmp_path, env=child) == (own.resolve(), False)


def test_a_reviewer_restored_to_a_relative_own_store_follows_the_next_switch(tmp_path):
    """Bug: the child got an absolute store beside a relative own-store mark, so a start inside
    it took that store for the operator's own and ignored the next switch."""
    (chosen := tmp_path / "chosen").mkdir()
    own = dict.fromkeys(("CLAUDE_CONFIG_DIR", "ORCA_CLAUDE_USER_CONFIG_DIR"), "own")
    parent = env_with_scrubbed_api_keys()[0] | {"HOME": str(tmp_path)} | own
    selection = paths.claude_selection(tmp_path, parent)
    selection.parent.mkdir(parents=True)
    selection.write_text("")
    fake = FakeReviewRuntime()
    target = ReviewTarget(prompt="Review.", cwd=".")
    run_review(ReviewDirection.CODEX_TO_CLAUDE, target, runner=fake, env=parent)
    (child,) = fake.envs
    selection.write_text(f"{chosen}\n")
    assert paths.claude_store(tmp_path, env=child) == (chosen, True)


def test_reviewer_nonzero_without_denial_evidence_is_execution_failure():
    """A reviewer's own words, such as an auth error, name no refused control."""
    fake = FakeReviewRuntime()
    fake.set_review_output("", stderr="auth failed", returncode=1)

    with pytest.raises(CrossToolReviewError) as raised:
        run_review(
            ReviewDirection.CODEX_TO_CLAUDE,
            ReviewTarget(prompt="Review.", cwd="."),
            runner=fake,
            env={},
        )

    assert raised.value.category.value == "EXECUTION_FAILURE"
    assert raised.value.stderr_tail == ("auth failed",)


@pytest.mark.parametrize(
    "stdout,category",
    [
        ('{"permission_denials":[]}', "EXECUTION_FAILURE"),
        ('{"permission_denials":[{"tool":"Bash"}]}', "CONTROL_FAILURE"),
        ("truncated output: permission denied while reading", "EXECUTION_FAILURE"),
        ("the reviewer quoted a 403 Forbidden response", "EXECUTION_FAILURE"),
        ('{"findings": [', "EXECUTION_FAILURE"),
    ],
)
def test_nonzero_requires_actual_permission_denial_evidence(stdout, category):
    fake = FakeReviewRuntime()
    fake.set_review_output(stdout, returncode=1)

    with pytest.raises(CrossToolReviewError) as raised:
        run_review(
            ReviewDirection.CODEX_TO_CLAUDE,
            ReviewTarget(prompt="Review.", cwd="."),
            runner=fake,
            env={},
        )

    assert raised.value.category.value == category
    assert raised.value.raw_stdout == stdout


def test_formatted_denial_after_a_stderr_banner_is_a_control_failure():
    """Joining the banner to formatted stdout left no line or whole text that parsed as JSON."""
    fake = FakeReviewRuntime()
    stdout = json.dumps({"permission_denials": [{"tool": "Bash"}]}, indent=2)
    fake.set_review_output(stdout, stderr="Reading prompt from stdin...", returncode=1)

    with pytest.raises(CrossToolReviewError) as raised:
        run_review(
            ReviewDirection.CODEX_TO_CLAUDE,
            ReviewTarget(prompt="Review.", cwd="."),
            runner=fake,
            env={},
        )

    assert raised.value.category.value == "CONTROL_FAILURE"


def test_invalid_json_quoting_forbidden_keeps_its_class():
    fake = FakeReviewRuntime()
    fake.set_review_output("Access is forbidden here, so no JSON follows.", returncode=0)

    with pytest.raises(CrossToolReviewError) as raised:
        run_review(
            ReviewDirection.CODEX_TO_CLAUDE,
            ReviewTarget(prompt="Review.", cwd="."),
            runner=fake,
            env={},
        )

    assert raised.value.category.value == "INVALID_REVIEWER_JSON"


@pytest.mark.parametrize(
    "direction, terminal, expected_state",
    [
        (ReviewDirection.CODEX_TO_CLAUDE, ("before", False), "unchanged"),
        (ReviewDirection.CODEX_TO_CLAUDE, ("after", False), "changed"),
        (ReviewDirection.CODEX_TO_CLAUDE, CrossToolReviewError("fatal"), "unverified"),
        (ReviewDirection.CLAUDE_TO_CODEX, ("before", False), "unchanged"),
    ],
)
def test_timeout_stays_primary_and_records_one_terminal_git_assessment(
    direction: ReviewDirection, terminal, expected_state: str, monkeypatch
):
    fake = FakeReviewRuntime()
    fake.worktrees = [("before", False), terminal]
    monkeypatch.setattr(review_run, "_worktree", fake.worktree)
    fake.set_review_exception(subprocess.TimeoutExpired(cmd=["claude"], timeout=600))

    with pytest.raises(CrossToolReviewError) as raised:
        run_review(
            direction,
            ReviewTarget(prompt="Review.", cwd="."),
            runner=fake,
            env={},
        )

    assert raised.value.category.value == "TIMEOUT"
    assert raised.value.mutation_state == expected_state
    assert [command[0] for command in fake.commands].count(direction.value.split("-")[-1]) == 1
    assert not fake.worktrees
    if direction == ReviewDirection.CLAUDE_TO_CODEX:
        codex_command = next(command for command in fake.commands if command[0] == "codex")
        schema_path = Path(codex_command[codex_command.index("--output-schema") + 1])
        assert not schema_path.exists()


@pytest.mark.parametrize(
    "envelope",
    [
        {"type": "result", "is_error": True, "result": '{"findings":[]}'},
        {"type": "result", "is_error": False},
        {"type": "result", "is_error": False, "result": 42},
    ],
)
def test_claude_error_or_invalid_envelope_is_invalid_reviewer_json(envelope: dict[str, object]):
    fake = FakeReviewRuntime()
    fake.set_review_output(json.dumps(envelope))

    with pytest.raises(CrossToolReviewError) as raised:
        run_review(
            ReviewDirection.CODEX_TO_CLAUDE,
            ReviewTarget(prompt="Review.", cwd="."),
            runner=fake,
            env={},
        )

    assert raised.value.category.value == "INVALID_REVIEWER_JSON"


def test_codex_to_claude_streams_large_prompt_over_stdin_not_argv():
    fake = FakeReviewRuntime()
    large_marker = "review-payload-marker-" * 2_000
    run_review(
        ReviewDirection.CODEX_TO_CLAUDE,
        ReviewTarget(prompt=large_marker, cwd="."),
        runner=fake,
        env={},
    )

    claude_command = next(command for command in fake.commands if command[0] == "claude")
    assert not any(large_marker in part for part in claude_command)
    assert fake.stdin_texts[0] is not None
    assert large_marker in fake.stdin_texts[0]


def test_run_review_normalizes_claude_json_envelope_stdout():
    fake = FakeReviewRuntime()
    fake.set_review_output(
        json.dumps(
            {
                "type": "result",
                "subtype": "success",
                "is_error": False,
                "result": VALID_REVIEW_JSON,
                "usage": {**USAGE, "service_tier": "standard", "server_tool_use": {}},
            }
        )
    )
    result = run_review(
        ReviewDirection.CODEX_TO_CLAUDE,
        ReviewTarget(prompt="Review.", cwd="."),
        runner=fake,
        env={},
    )
    assert result.findings[0].title == "Missing guard"
    assert result.usage == USAGE


def test_codex_reviewer_usage_is_the_last_reported_total():
    """The weekly comparison reads review cost from the saved result, so Codex's total is kept."""
    fake = FakeReviewRuntime()
    stderr = "tokens used\n9\nprogress\ntokens used\n12,345\n"
    fake.set_review_output(CLEAN_REVIEW_JSON, stderr=stderr)
    target = ReviewTarget(prompt="Review.", cwd=".")
    result = run_review(ReviewDirection.CLAUDE_TO_CODEX, target, runner=fake, env={})
    assert result.usage == {"tokens_used": 12345}


@pytest.mark.parametrize(
    "result_text",
    [
        f"```json\n{VALID_REVIEW_JSON}\n```",
        f"Here is the review:\n```json\n{VALID_REVIEW_JSON}\n```",
        f"Review result follows.\n{VALID_REVIEW_JSON}\nEnd.",
    ],
)
def test_run_review_extracts_json_after_claude_envelope_unwrap(result_text: str):
    fake = FakeReviewRuntime()
    fake.set_review_output(
        json.dumps(
            {
                "type": "result",
                "subtype": "success",
                "is_error": False,
                "result": result_text,
            }
        )
    )
    result = run_review(
        ReviewDirection.CODEX_TO_CLAUDE,
        ReviewTarget(prompt="Review.", cwd="."),
        runner=fake,
        env={},
    )
    assert result.findings[0].title == "Missing guard"
