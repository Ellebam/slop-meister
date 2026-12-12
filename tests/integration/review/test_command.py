"""Migrated cross-tool review regressions."""

from __future__ import annotations

import json
from pathlib import Path
import stat

import pytest

from slopmeister import paths
from slopmeister.review.command import (
    build_review_command,
    cleanup_schema_file,
)
from slopmeister.review.process import codex_child_env
from slopmeister.review.prompt import ReviewTarget
from slopmeister.review.schema import (
    CrossToolReviewError,
    ReviewDirection,
    ReviewErrorCategory,
    review_json_schema,
)
from tests.support.review_helpers import (
    CONFIG,
)


def _assert_finding_schema(schema):
    required = ["evidence", "failure", "file", "line", "severity", "suggested_action", "title"]
    item = schema["properties"]["findings"]["items"]
    assert schema == json.loads(review_json_schema())
    assert schema["additionalProperties"] is False
    assert schema["required"] == ["findings", "security_lens"]
    assert item["additionalProperties"] is False
    assert item["required"] == required
    assert set(item["properties"]) == set(required)
    assert item["properties"]["severity"] == {
        "enum": ["MUST-FIX", "SHOULD-FIX"],
        "type": "string",
    }
    assert item["properties"]["evidence"]["minItems"] == 1
    assert item["properties"]["line"] == {"minimum": 1, "type": "integer"}


def _claude_settings(checkout, text):
    path = checkout / "dist/claude/settings.json"
    path.parent.mkdir(parents=True)
    path.write_text(text)


def test_claude_reviewer_can_run_commands_but_has_no_edit_tools(tmp_path, monkeypatch):
    """Escaping bug: a read-only reviewer could not run `git diff` or the tests it judged."""
    # The reviewed branch weakens its own rendered rules, which must not reach its reviewer.
    _claude_settings(
        tmp_path, '{"permissions":{"deny":["Bash(x)"]},"autoMode":{"soft_deny":["x"]}}'
    )
    monkeypatch.chdir(tmp_path)
    argv = build_review_command(
        ReviewDirection.CODEX_TO_CLAUDE,
        ReviewTarget("Review this diff.", str(tmp_path)),
    )
    tools = set(argv[argv.index("--tools") + 1].split(","))
    forbidden = {"Agent", "Edit", "MCP", "NotebookEdit", "WebFetch", "WebSearch", "Write", "all"}

    assert tools == {"Bash", "Read", "Grep", "Glob"}
    assert tools.isdisjoint(forbidden)
    assert argv[argv.index("--permission-mode") + 1] == "auto"
    root = Path(__file__).resolve().parents[3]
    rendered = json.loads((root / "dist/claude/settings.json").read_text())
    assert json.loads(argv[argv.index("--settings") + 1]) == {
        "permissions": {"deny": rendered["permissions"]["deny"]},
        "autoMode": {"soft_deny": rendered["autoMode"]["soft_deny"]},
    }


@pytest.mark.parametrize(
    "text",
    [
        None,
        "{",
        "[]",
        '{"autoMode":{"soft_deny":["x"]}}',
        '{"permissions":{"deny":[]},"autoMode":{"soft_deny":["x"]}}',
        '{"permissions":{"deny":[" "]},"autoMode":{"soft_deny":["x"]}}',
        '{"permissions":{"deny":"Bash(x)"},"autoMode":{"soft_deny":["x"]}}',
        '{"permissions":{"deny":["Bash(x)"]},"autoMode":{"soft_deny":[null]}}',
    ],
)
def test_claude_reviewer_never_starts_without_its_rules(tmp_path, monkeypatch, text):
    if text is not None:
        _claude_settings(tmp_path, text)
    monkeypatch.setattr(paths, "DIST", tmp_path / "dist")
    with pytest.raises(CrossToolReviewError, match="from .*settings.json") as refusal:
        build_review_command(ReviewDirection.CODEX_TO_CLAUDE, ReviewTarget("x"), config=CONFIG)
    assert refusal.value.category == ReviewErrorCategory.START_PRECONDITION


def test_codex_output_schema_uses_file_path_not_inline_json():
    target = ReviewTarget(prompt="Review this diff.")
    codex_argv = build_review_command(
        ReviewDirection.CLAUDE_TO_CODEX,
        target,
    )
    schema_arg = codex_argv[codex_argv.index("--output-schema") + 1]
    assert not schema_arg.lstrip().startswith("{")
    schema_path = Path(schema_arg)
    try:
        assert schema_path.is_file()
        assert stat.S_IMODE(schema_path.stat().st_mode) == 0o600
        schema = json.loads(schema_path.read_text(encoding="utf-8"))
    finally:
        schema_path.unlink(missing_ok=True)
    _assert_finding_schema(schema)


def test_codex_output_schema_file_is_unique():
    target = ReviewTarget(prompt="Review this diff.")
    first = build_review_command(
        ReviewDirection.CLAUDE_TO_CODEX,
        target,
    )
    second = build_review_command(
        ReviewDirection.CLAUDE_TO_CODEX,
        target,
    )
    first_path = Path(first[first.index("--output-schema") + 1])
    second_path = Path(second[second.index("--output-schema") + 1])
    try:
        assert first_path != second_path
        assert first_path.is_file()
        assert second_path.is_file()
        assert stat.S_IMODE(first_path.stat().st_mode) == 0o600
        assert stat.S_IMODE(second_path.stat().st_mode) == 0o600
    finally:
        first_path.unlink(missing_ok=True)
        second_path.unlink(missing_ok=True)


def test_codex_reviewer_runs_without_plugins_or_notify():
    """Escaping bug: a plugin refresh and the notify program outlived the reviewer."""
    argv = build_review_command(
        ReviewDirection.CLAUDE_TO_CODEX, ReviewTarget(prompt="x"), config=CONFIG
    )
    Path(argv[argv.index("--output-schema") + 1]).unlink(missing_ok=True)
    assert argv[argv.index("--disable") + 1] == "plugins"
    assert "notify=[]" in argv


def test_codex_reviewer_disables_the_workspace_mcp_servers(tmp_path):
    """Escaping bug: a required write server refused the reviewer parent and ended the session."""
    (tmp_path / ".codex").mkdir()
    (tmp_path / ".codex/config.toml").write_text(
        '[mcp_servers.jira_write]\ncommand="adapter"\nrequired=true\n'
        '[mcp_servers."docs.prod"]\nurl="https://user:hunter2@example.invalid"\nrequired=true\n'
    )
    argv = build_review_command(
        ReviewDirection.CLAUDE_TO_CODEX, ReviewTarget("x", str(tmp_path)), config=CONFIG
    )
    Path(argv[argv.index("--output-schema") + 1]).unlink(missing_ok=True)
    override = argv.index(
        # A dotted name needs a quoted key, which Codex accepts only inside the value. Without a
        # transport Codex refuses a server it has not loaded from an untrusted workspace.
        'mcp_servers={"jira_write"={enabled=false,command="disabled"},'
        '"docs.prod"={enabled=false,url="disabled"}}'
    )
    assert argv[override - 1] == "--config"
    assert override < len(argv) - 1
    # Escaping bug: a transport copied into argv showed its credentials in the process list.
    assert "hunter2" not in " ".join(argv)


def test_codex_reviewer_disables_the_mcp_servers_of_its_profile(tmp_path):
    """Bug: the reviewer ran the selected profile's servers, which a review has no authority for."""
    (tmp_path / "profile").mkdir()
    (tmp_path / "profile/config.toml").write_text('[mcp_servers.profile_tool]\ncommand="tool"\n')
    env = {"CODEX_HOME": str(tmp_path / "profile"), "HOME": str(tmp_path)}
    argv = build_review_command(
        ReviewDirection.CLAUDE_TO_CODEX, ReviewTarget("x", str(tmp_path)), config=CONFIG, env=env
    )
    Path(argv[argv.index("--output-schema") + 1]).unlink(missing_ok=True)
    assert 'mcp_servers={"profile_tool"={enabled=false,command="disabled"}}' in argv


def test_build_command_uses_allowlisted_argv_and_tester_capabilities():
    target = ReviewTarget(prompt="Review this diff.")
    codex_argv = build_review_command(ReviewDirection.CLAUDE_TO_CODEX, target, config=CONFIG)
    claude_argv = build_review_command(ReviewDirection.CODEX_TO_CLAUDE, target, config=CONFIG)
    Path(codex_argv[codex_argv.index("--output-schema") + 1]).unlink(missing_ok=True)

    assert codex_argv[:2] == ["codex", "exec"]
    settings = [codex_argv[i + 1] for i, part in enumerate(codex_argv) if part == "--config"]
    assert "--sandbox" not in codex_argv
    assert "-a" not in codex_argv
    assert "-m" not in codex_argv
    assert "-c" not in codex_argv
    assert "--ephemeral" in codex_argv
    assert codex_argv[codex_argv.index("--model") + 1] == "codex-model-x"
    assert "model_reasoning_effort='medium'" in settings
    assert claude_argv[:2] == ["claude", "-p"]
    assert claude_argv[claude_argv.index("--permission-mode") + 1] == "auto"
    assert claude_argv[claude_argv.index("--model") + 1] == "claude-model-x"
    assert claude_argv[claude_argv.index("--effort") + 1] == "low"
    assert "Review this diff." not in claude_argv
    assert claude_argv[claude_argv.index("--tools") + 1] == "Bash,Read,Grep,Glob"
    # Escaping bug: the reviewed checkout's own hooks and settings run under the reviewer,
    # and both reviewers keep a transcript of field content under HOME.
    for flag in ("--restricted", "--strict-mcp-config", "--no-session-persistence"):
        assert flag in claude_argv
    assert json.loads(claude_argv[claude_argv.index("--json-schema") + 1]) == json.loads(
        review_json_schema()
    )
    assert all(isinstance(part, str) for part in codex_argv + claude_argv)
    assert "shell" not in codex_argv + claude_argv


def test_the_codex_reviewer_keeps_approvals_without_bypass_mode():
    """Bug: an ask-first worker's review started Codex in bypass mode without the plot's opt-in."""
    argv = build_review_command(ReviewDirection.CLAUDE_TO_CODEX, ReviewTarget("x"), config=CONFIG)
    cleanup_schema_file(argv)
    settings = [argv[i + 1] for i, part in enumerate(argv) if part == "--config"]
    assert "--dangerously-bypass-approvals-and-sandbox" not in argv
    assert {'approval_policy="on-request"', 'approvals_reviewer="auto_review"'} <= set(settings)
    assert 'sandbox_mode="danger-full-access"' in settings


REVIEWERS = {tool: ReviewDirection(f"claude-to-{tool}") for tool in ("claude", "codex", "agy")}


@pytest.mark.parametrize("direction", REVIEWERS.values())
def test_read_dirs_reach_claude_and_agy_only_as_literal_arguments(tmp_path, direction):
    """Extra input paths must not become shell fragments or writable Codex roots."""
    directories = [tmp_path / "with spaces", tmp_path / "$(touch injected);*--tools=Bash"]
    for directory in directories:
        directory.mkdir()
    target = ReviewTarget(
        "Read named files.", str(tmp_path), read_dirs=tuple(str(p) for p in directories)
    )
    argv = build_review_command(direction, target, config=CONFIG)
    resolved = [str(p.resolve()) for p in directories]
    try:
        if direction.reviewer == "claude":
            assert argv.count("--add-dir") == 1
            assert argv[argv.index("--add-dir") + 1 :] == resolved
            assert argv[argv.index("--tools") + 1] == "Bash,Read,Grep,Glob"
            assert argv[argv.index("--permission-mode") + 1] == "auto"
            assert all(
                flag in argv
                for flag in ("--restricted", "--strict-mcp-config", "--no-session-persistence")
            )
        elif direction.reviewer == "agy":
            assert [argv[i + 1] for i, part in enumerate(argv) if part == "--add-dir"] == resolved
            assert argv[argv.index("--mode") + 1] == "plan" and "--sandbox" in argv
        else:
            assert "--add-dir" not in argv
            assert 'approval_policy="on-request"' in argv
    finally:
        cleanup_schema_file(argv)


@pytest.mark.parametrize("direction", [REVIEWERS["claude"], REVIEWERS["codex"]])
def test_check_target_reaches_its_guide_and_asks_for_scenarios(tmp_path, direction):
    """Claude's restricted file tools reach only granted roots, the check root holds the guide."""
    root = tmp_path / "run-one"
    (root / "checkout").mkdir(parents=True)
    target = ReviewTarget(
        "Review.", str(root / "checkout"), check_root=str(root), scenarios=("basic",)
    )
    argv = build_review_command(direction, target, config=CONFIG)
    try:
        if direction.reviewer == "claude":
            assert argv[argv.index("--add-dir") + 1 :] == [str(root)]
            schema = json.loads(argv[argv.index("--json-schema") + 1])
        else:
            assert "--add-dir" not in argv
            schema = json.loads(Path(argv[argv.index("--output-schema") + 1]).read_text())
            assert "Scenario IDs: basic." in argv[-1]
        assert schema == json.loads(review_json_schema(check=True))
        assert {"scenarios", "guide_findings"} <= set(schema["required"])
    finally:
        cleanup_schema_file(argv)


def test_a_relative_codex_store_reaches_the_reviewer_as_the_profile_it_was_read_from(
    tmp_path, monkeypatch
):
    """Bug: a relative CODEX_HOME disabled the servers of one profile and the reviewer, run in
    the review folder, loaded another."""
    for folder, server in (("lead", "lead_tool"), ("review", "review_tool")):
        (tmp_path / folder / "profile").mkdir(parents=True)
        (tmp_path / folder / "profile/config.toml").write_text(
            f'[mcp_servers.{server}]\ncommand="tool"\n'
        )
    monkeypatch.chdir(tmp_path / "lead")
    env = codex_child_env({"CODEX_HOME": "profile", "HOME": str(tmp_path)})
    assert env["CODEX_HOME"] == str(tmp_path / "lead/profile")
    target = ReviewTarget("x", str(tmp_path / "review"))
    argv = build_review_command(ReviewDirection.CLAUDE_TO_CODEX, target, config=CONFIG, env=env)
    Path(argv[argv.index("--output-schema") + 1]).unlink(missing_ok=True)
    assert 'mcp_servers={"lead_tool"={enabled=false,command="disabled"}}' in argv
