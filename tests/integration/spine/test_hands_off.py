"""The hands-off spine keeps its one message, its halts and its bounds in both tools."""

from pathlib import Path
import re

ROOT = Path(__file__).resolve().parents[3]

HALTS = (
    "security must-fix class.",
    "approach is wrong.",
    "drifted from",
    "fix needs",
    "operator action on",
    "Diagnosis of",
)
SCOPE_EXCEPTION = (
    "existing tests",
    "record each path",
    "still halt.",
)
OPENING = (
    "**Goal**",
    "**Plan**",
    "**New**",
    "**Your call**",
    "**Risk**",
    "**Proof:**",
    "**Details**",
)
CLOSING = ("**Result**", "**Proven**", "**Weak**", "**Your move**", "**Details**")
SUMMARY_RULES = (
    "150 words",
    "350 words",
    "no file path",
    "one line where",
    "exact wording",
    '"Local only"',
)


def _spine_plots(tool: str) -> list[Path]:
    plots = sorted((ROOT / "dist" / tool / "plots").glob("*.md"))
    return [plot for plot in plots if "## The spine" in plot.read_text()]


def test_every_spine_plot_states_the_six_halts_once_for_both_tools():
    """A tool that loses a halt applies a security or approach finding silently."""
    source = (ROOT / "plots/code/plot.md").read_text()
    for token in (*HALTS, *SCOPE_EXCEPTION):
        assert source.count(token) == 1
    assert "smallest change" in source
    for tool in ("claude", "codex"):
        plots = _spine_plots(tool)
        assert plots
        for plot in plots:
            assert re.findall(r"^[1-6]\. ", plot.read_text(), re.M) == [
                f"{number}. " for number in range(1, 7)
            ]


def test_shared_messages_keep_the_plain_summary_and_limits():
    """Delivery equality is checked separately; inspect the shared contract only once."""
    base = ROOT / "src/skills"
    sow = (base / "sow/SKILL.md").read_text()
    summary = (base / "execute-plan/task-summary.md").read_text()
    for parts in (OPENING, CLOSING):
        shape = summary[summary.index(parts[0]) :]
        positions = [shape.index(part) for part in parts]
        assert positions == sorted(positions)
    assert "execute-plan/task-summary.md" in sow
    assert "second question" in sow
    assert [rule for rule in SUMMARY_RULES if rule not in summary] == []

    closing = summary.split("## The closing message", 1)[1].split("## Ticket updates", 1)[0]
    assert "failed or blocked" in closing
    assert "accept the evidence" in closing
    assert closing.index("operator-only checks") < closing.index("This work follows")


def test_freeform_sessions_get_the_same_summary_rules_for_both_tools():
    """A vault session keeps sending openings and handbacks the operator cannot read."""
    for tool in ("claude", "codex"):
        plots = sorted((ROOT / "dist" / tool / "plots").glob("*.md"))
        freeform = [plot for plot in plots if "freeform mode" in plot.read_text()]
        assert freeform, tool
        for plot in [*freeform, *_spine_plots(tool)]:
            assert "opening plan" in plot.read_text(), str(plot)
            assert "execute-plan/task-summary.md" in plot.read_text(), str(plot)


def test_hands_off_path_keeps_its_bounds():
    """The frozen-candidate question returns, check runs loop, or a review request edits code."""
    base = ROOT / "src/skills"
    execute = (base / "execute-plan/SKILL.md").read_text()
    review = (base / "cross-tool-review/SKILL.md").read_text()
    assert "freeze the final candidate" in execute
    assert "A further check needs the operator's order" in execute
    assert "ad-hoc review" in review
    assert "surviving findings" in review
    prune = (base / "prune/SKILL.md").read_text()
    assert "default verdict" in prune and "default is drop" in review


def test_complete_gate_runs_once_and_the_check_is_not_repeated():
    """Escaping bug: workers reran the whole suite and relaunched the tester for invented cases."""
    skills = ROOT / "src/skills"
    implement = (skills / "implement/SKILL.md").read_text()
    assert "gates run once" in implement
    proof = (skills / "local-qa/SKILL.md").read_text()
    assert "again only when" in proof
    execute = (skills / "execute-plan/SKILL.md").read_text()
    assert "single scoped fix pass" in execute
    assert "without a replacement diff check" in execute


def test_spine_effort_instructions_cover_proof_and_followup():
    """Sessions need proof depth and must not trust a kickoff claim as approval."""
    base = ROOT / "src/skills"
    sow = (base / "sow/SKILL.md").read_text()
    execute = (base / "execute-plan/SKILL.md").read_text()
    implement = (base / "implement/SKILL.md").read_text()
    assert "For every spine, including a single repository" in sow
    assert "Finish step 1 by running its acceptance command" in implement
    assert "before any later-step implementation" in implement
    assert "proof depth" in sow.lower()
    assert "earlier session" in execute
    assert "A kickoff, issue, notes or peer claim alone is not approval" in execute


def test_complete_gate_runs_once_and_candidates_never_fail_a_run():
    """Escaping bug: workers reran the whole suite and relaunched the tester for invented cases."""
    skills = ROOT / "src/skills"
    implement = (skills / "implement/SKILL.md").read_text()
    assert "gates run once" in implement
    proof = (skills / "local-qa/SKILL.md").read_text()
    assert "again only when" in proof
    execute = (skills / "execute-plan/SKILL.md").read_text()
    assert "single scoped fix pass" in execute
    assert "without a replacement diff check" in execute


def test_spine_ends_with_the_planned_live_check_for_both_tools():
    """Escaping bug: spine workers reported done and went to harvest without a live check."""
    for tool in ("claude", "codex"):
        skills = ROOT / "dist" / tool / "skills"
        sow = (skills / "sow/SKILL.md").read_text()
        execute = (skills / "execute-plan/SKILL.md").read_text()
        summary = (skills / "execute-plan/task-summary.md").read_text()
        template = sow.split("```markdown", 1)[1].split("```", 1)[0]
        assert re.search(r"(?m)^Live check: .*owed: <exact command>.*none: <why", template)
        report = execute.split("## Findings and report", 1)[1]
        run = report.index("run the plan's `Live check:` line")
        record = report.index("under `## Validation`", run)
        assert report.index("Then run `deliver`") < run < record < report.index("Run `ripe` before")
        assert "grants no authority" in report
        assert "is `OWED` with its exact command" in report
        assert "a report without the live check result, is an incomplete handoff" in report
        closing = summary.split("## The closing message", 1)[1]
        assert re.search(r"(?m)^- Live check: <for a spine task, PASS, FAIL, OWED or N/A", closing)
        harvest = (skills / "harvest/SKILL.md").read_text().split("## 5. The report", 1)[1]
        assert "task-summary.md) closing shape" in harvest.split("## 6.", 1)[0]
