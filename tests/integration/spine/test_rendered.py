"""The rendered execute-plan path and its guide and review procedures."""

from pathlib import Path
import re

import pytest

from tests.integration.spine import adapters

ROOT = Path(__file__).resolve().parents[3]
SUMMARY = ROOT / "src/skills/execute-plan/task-summary.md"
SUMMARY_CALLERS = ("deliver", "test-guide", "execute-plan", "harvest")
STAGES = [
    "1. Run `implement`",
    "2. Run `local-qa`",
    '3. With `commit = "deny"`',
    "4. Promote",
    "5. Push nothing before",
    "6. Run",
    "Then run `deliver`",
]


def _frontmatter(path: Path) -> str:
    return path.read_text().split("---", 2)[1]


def _assert_operator_gates(skills: Path, tool: str) -> None:
    """Merge and harvest have no invocation gate. A marked relay or a verified board order starts
    them, and a gate would only refuse the order it exists to carry out. Merge's own body keeps
    the order check, so a kickoff or note claim still merges nothing."""
    for name in ("merge", "harvest"):
        if tool == "claude":
            assert "disable-model-invocation" not in _frontmatter(skills / name / "SKILL.md")
        else:
            assert not (skills / name / "agents/openai.yaml").exists()
    assert "are never operator intent to merge" in (skills / "merge/SKILL.md").read_text()


def _rendered_chain(tool: str) -> None:
    skills = ROOT / "dist" / tool / "skills"
    procedure = (skills / "execute-plan/SKILL.md").read_text()
    if tool == "claude":
        assert "disable-model-invocation: true" not in procedure.split("---", 2)[1]
    else:
        assert not (skills / "execute-plan/agents/openai.yaml").exists()
    review = _frontmatter(skills / "cross-tool-review/SKILL.md")
    assert "disable-model-invocation: true" not in review
    _assert_operator_gates(skills, tool)
    positions = [procedure.index(stage) for stage in STAGES]
    assert positions == sorted(positions)


def test_rendered_chain_preserves_decision_gates_and_selected_order():
    for tool in ("claude", "codex"):
        _rendered_chain(tool)


def _assert_payload(payload: dict, tool: str, directory: str) -> None:
    prefix = f"{directory}/skills/execute-plan/"
    text = payload[prefix + "SKILL.md"][0].decode()
    if tool == "claude":
        assert "disable-model-invocation: true" not in text.split("---", 2)[1]
    else:
        assert "name: execute-plan" in text.split("---", 2)[1]
        assert prefix + "agents/openai.yaml" not in payload
    assert payload[prefix + "task-summary.md"][0] == SUMMARY.read_bytes()


@pytest.mark.parametrize("target", ("slopmeister", "example-app"))
def test_execute_plan_reaches_launcher_payload_and_summary(target):
    """A source-only rename can silently drop discovery through either delivery manifest."""
    payload = adapters.installer_payload(target)
    for tool, directory in (("claude", ".claude"), ("codex", ".agents")):
        _assert_payload(payload, tool, directory)


def test_summary_reaches_every_handoff_without_tool_drift():
    """A missing caller reference or one-tool change silently revives competing handoffs."""
    expected = SUMMARY.read_bytes()
    for tool in ("claude", "codex"):
        base = ROOT / "dist" / tool / "skills"
        summary = base / "execute-plan/task-summary.md"
        assert summary.read_bytes() == expected
        for name in SUMMARY_CALLERS:
            caller = base / name / "SKILL.md"
            _assert_caller_links(caller, summary)
            # A target renders only what it varies, so its tree is an overlay rather than a
            # delivery layout and the relative link resolves only once the installer puts every
            # skill side by side. Compare the link text instead of following it.
            varied = ROOT / "dist" / tool / "targets/example-app/skills" / name / "SKILL.md"
            if varied.exists():
                assert _summary_links(varied) == _summary_links(caller), str(varied)
        for plot in (ROOT / "dist" / tool / "plots").glob("*.md"):
            text = plot.read_text()
            if "## The spine" in text:
                assert "execute-plan/task-summary.md" in text, str(plot)


def test_review_replays_final_result_and_bounds_replacement():
    """Bug: a changed prompt silently buys another completed review, or replacement loops review."""
    review = (ROOT / "src/skills/cross-tool-review/SKILL.md").read_text()
    assert "launcher-confirmed task identity" in review
    assert "review replace --mode <plan|diff>" in review
    assert "Never replace a result from review findings alone" in review
    assert "A third or later review of the same task and mode is a review loop" in review
    assert "Before each such review, stop and send" in review
    assert "never lifts this limit" in review
    assert "Each operator answer orders one review" in review


def _summary_links(caller: Path) -> list[str]:
    return re.findall(r"\[[^]]+\]\(([^)]+task-summary\.md)\)", caller.read_text())


def _assert_caller_links(caller: Path, summary: Path) -> None:
    links = _summary_links(caller)
    assert len(links) == 1, str(caller)
    assert all((caller.parent / link).resolve() == summary.resolve() for link in links)


def test_command_guide_has_runnable_scenarios():
    """Bug: a command change gets a guide that the tester cannot run or parse."""
    source = (ROOT / "src/skills/test-guide/SKILL.md").read_text()
    assert "### Scenario <id>: <title>" in source
    assert "expected output" in source


def test_interrupted_review_instructions_stop_without_reinvocation():
    """Bug: an uncertain live reviewer is reinvoked and spends the review twice."""
    source = (ROOT / "src/skills/cross-tool-review/SKILL.md").read_text()
    assert "never reinvoke" in source


def test_commit_and_shipping_permissions_select_continuations_without_blocking_review():
    """Bug: commit-deny testing changes authority or review consumes an untested candidate."""
    execute = (ROOT / "src/skills/execute-plan/SKILL.md").read_text()
    review = (ROOT / "src/skills/cross-tool-review/SKILL.md").read_text()
    assert '`commit = "allow"`' in execute and '`commit = "deny"`' in execute
    assert "--candidate" in execute and "--candidate" in review
    assert "Shipping: N/A" in execute
    assert "final candidate" in execute
    assert "final candidate" in review
    assert "one consent block for the step's foreseeable exact actions" in execute
    assert "working agreement's consent rule" in execute
    assert "that separate action changes no saved permission" in execute
    assert execute.index("candidate verify-commit") < execute.index("then push only that verified")


def test_every_executed_delivery_waits_for_its_verdict_before_a_push():
    """Bug: a freeform or harvest push delivers executed changes with no verdict or exception."""
    ship = (ROOT / "src/skills/deliver/SKILL.md").read_text()
    assert (
        "Push nothing for a delivery that changes something a program or a session executes" in ship
    )
    assert '--exempt-reason "operator exception: <order>"' in ship
    assert "A security must-fix finding cannot be accepted" in ship
    assert "a replayed result of an earlier delivery covers nothing" in ship
    assert (
        "only when HEAD is its gate's `Tested:` commit or adds only the recorded scoped fix" in ship
    )
    assert "When this task has no saved diff result yet, pass it" in ship
    for plot in ("code", "freeform"):
        text = (ROOT / "plots" / plot / "plot.md").read_text()
        assert "follows `execute-plan` steps 2 to 6 and its findings paragraph" in text, plot


def test_guide_cleanup_preserves_changed_files_for_any_subject():
    """Bug: guide cleanup deletes a file modified by the subject or an unrecorded file."""
    source = (ROOT / "src/skills/test-guide/SKILL.md").read_text()
    assert "bytes still match" in source
    assert "unrecorded files" in source


def test_native_review_route_keeps_the_subject_at_the_reviewed_checkout():
    """The review must use its native allow while still reviewing the worker's candidate."""
    source = (ROOT / "src/skills/cross-tool-review/SKILL.md").read_text()
    command = source.index("review review --direction")
    assert source.index("Read `source_root` from the saved launcher state") < command
    assert source.index("confirm it matches the delivered ordinary-review allow") < command
    assert "pass that same worktree to `--cwd`" in source
    assert "--guide <absolute guide>" in source


def test_promotion_prunes_candidates_before_adding_tests():
    """Bug: a speculative tester candidate becomes a permanent regression test."""
    source = (ROOT / "src/skills/execute-plan/SKILL.md").read_text()
    step = source[source.index("4. Promote") : source.index("5. Push nothing before")]
    assert "Invoke `prune`" in step


def test_harvest_does_not_finish_with_a_failed_vault_commit():
    source = (ROOT / "src/skills/harvest/SKILL.md").read_text()
    assert "commit that stays refused means not finished" in source


def test_harvest_requires_clean_named_vault_results():
    text = (ROOT / "src/skills/harvest/SKILL.md").read_text()
    assert "each note this session edited shows clean" in text
    assert "another session's change stays as it is" in text


def test_review_replays_final_result_and_has_explicit_operator_replacement():
    """Bug: a changed prompt silently buys another completed review."""
    review = (ROOT / "src/skills/cross-tool-review/SKILL.md").read_text()
    assert "launcher-confirmed task identity" in review
    assert "review replace --mode <plan|diff>" in review
    assert "delivered ordinary-review allow" in review
