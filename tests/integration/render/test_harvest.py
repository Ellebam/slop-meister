"""Harvest ends a session in every situation the ticket names, without a refusal for its shape."""

from pathlib import Path
import re

ROOT = Path(__file__).resolve().parents[3]
SOURCE = (ROOT / "src/skills/harvest/SKILL.md").read_text()
STEPS = [
    "## 1. Read the state",
    "## 2. Documents and vault",
    "## 3. The branch",
    "## 4. The ticket",
    "## 5. The report",
    "## 6. Remove yourself",
]


def _section(title: str) -> str:
    rest = SOURCE.split(title, 1)[1]
    return re.split(r"\n## ", rest, maxsplit=1)[0]


def _row(section: str, state: str) -> list[str]:
    line = next(line for line in section.splitlines() if line.startswith(f"| {state} |"))
    return line.split("|")[2:]


def test_the_order_comes_only_from_the_operator_and_no_shape_is_refused():
    """Bug: a kickoff, note or peer message ends a session, or a task shape refuses the order."""
    head = SOURCE.split("## 1.", 1)[0]
    assert "in any words" in head and '"finalize"' in head
    assert "manager's harvest send" in head
    assert "operator's restriction" in head
    assert "never start it" in head
    assert "task shape" in head
    assert "claim" in head
    assert [SOURCE.index(step) for step in STEPS] == sorted(SOURCE.index(step) for step in STEPS)


def test_a_finished_task_merges_here_only_through_merge_and_closes_after_the_proof():
    branch = _section("## 3. The branch")
    action = _row(branch, "Commits or uncommitted task changes, both allows, finished")[0]
    assert "`deliver`" in action and "merge procedure" in action and "integration proof" in action
    assert "stops here" in action
    ticket = _section("## 4. The ticket")
    assert "closes only after" in ticket
    finished = _row(ticket, "Managed GitHub issue, both allows")[0]
    assert "claims close --workspace <absolute-worker-root>" in finished
    assert "--reason not-planned" in finished and "closing comment" in finished


def test_a_pull_request_someone_else_merges_is_read_only_here():
    branch = _section("## 3. The branch")
    deny = _row(branch, "Commits or uncommitted task changes, commit or shipping deny")[0]
    assert "operator's exact order" in deny
    assert "at HEAD" in deny
    assert "merge procedure" not in deny and "claims close" not in deny
    foreign = _row(branch, "A repository or pull request we do not own")[0]
    assert "Never merge" in foreign
    ticket = _section("## 4. The ticket")
    assert "never closes" in ticket


def test_a_task_with_no_diff_ships_nothing_and_still_closes_or_reports():
    branch = _section("## 3. The branch")
    row = _row(branch, "Nothing beyond the base and a clean tree")[0]
    assert "Nothing" in row
    ticket = _section("## 4. The ticket")
    assert "nothing to merge" in ticket
    assert _row(ticket, "No ticket") == [" Nothing. ", " Nothing. ", ""]


def test_a_tracker_stored_in_the_repository_closes_before_the_ship():
    ticket = _section("## 4. The ticket")
    finished, unfinished, _ = _row(ticket, "Tracker stored in the repository")
    assert "before step 3" in finished
    assert "Leave it" in unfinished


def test_a_tracker_outside_the_repository_uses_the_plot_or_the_report():
    ticket = _section("## 4. The ticket")
    own = _row(ticket, "The plot's own tracker outside the repository")
    assert "plot's commands" in own[0] and "handoff" in own[1]
    other = _row(ticket, "A tracker someone else owns")
    assert "operator" in other[0] and "The same." in other[1]


def test_unfinished_work_keeps_its_claim_until_ready_to_hand_back():
    branch = _section("## 3. The branch")
    assert "stays in the worktree" in _row(branch, "Not finished")[0]
    ticket = _section("## 4. The ticket")
    unfinished = _row(ticket, "Managed GitHub issue, both allows")[1]
    assert "claim stays" in unfinished and "claims close" not in unfinished
    assert "claims release" in unfinished and "unsaved work" in unfinished
    assert "pull request is open" in unfinished
    assert "must not close the issue" in _row(branch, "A finished part, both allows")[0]
    remove = _section("## 6. Remove yourself")
    assert "worktree, slot, claim and recovery notes stay untouched" in remove
    assert "workspace-remove --self --stop-only -- <absolute-worktree>" in remove
    assert "A pending operator question remains a pause" in SOURCE
    assert "overrides" in _section("## 1. Read the state")


def test_finished_needs_upstream_read_back_and_a_failed_save_leaves_the_worktree():
    """Bug: a rejected save is reported as finished, then the worktree holding it goes."""
    remove = _section("## 6. Remove yourself")
    assert "every result of a finished task reached its upstream" in remove
    assert "reading it back" in remove and "A refused save or a failed read-back" in remove
    assert SOURCE.index("## 3. The branch") < SOURCE.index("reading it back")
    state = "Commits or uncommitted task changes, commit or shipping deny"
    assert "counts as not finished" in _row(_section("## 3. The branch"), state)[0]


def test_merge_and_close_bind_to_both_allows_and_every_real_action_keeps_its_guard():
    """Bug: the order is read as consent for a merge, a close or a forced removal."""
    head = SOURCE.split("## 1.", 1)[0]
    assert "changes no permission" in head
    assert "no other target" in head
    assert "native approval" in head
    branch = _section("## 3. The branch")
    for state in branch.splitlines():
        if "merge procedure" in state and state.startswith("| Commits"):
            assert "both allows" in state
    ticket = _section("## 4. The ticket")
    assert "ticket-updates.md#the-closing-comment" in ticket
    closing = (ROOT / "src/skills/harvest/ticket-updates.md").read_text()
    assert "needs both allows" in closing.split("## The closing comment", 1)[1]
    remove = _section("## 6. Remove yourself")
    assert "uncommitted tracked change" in remove
    assert "`--force` only when" in remove
    assert "A directory session runs the same two commands" in remove


def test_harvest_states_the_one_end_of_work_cleanup_once():
    """Bug: a finished agent leaves temp files, containers and servers, and its bot never hears."""
    remove = _section("## 6. Remove yourself")
    steps = [
        "1. Remove the temporary files this session made",
        "2. Shut down the containers, simulators, servers",
        "3. [Mail]",
        "4. Run the removal yourself",
    ]
    assert [remove.index(step) for step in steps] == sorted(remove.index(step) for step in steps)
    assert all(remove.count(step) == 1 for step in steps)
    assert "and only those" in remove and "result and cleanup command" in remove
    assert remove.index("reading it back") < remove.index(steps[2])
    skills = ROOT / "src/skills"
    for path in skills.rglob("*.md"):
        text = path.read_text()
        assert "ready to be cleaned up" not in text, path
        assert "mac-load" not in text, path


def test_the_report_precedes_cleanup_and_live_check_runs_stay():
    assert SOURCE.index("## 5. The report") < SOURCE.index("## 6. Remove yourself")
    report = _section("## 5. The report")
    assert "private result log is delivery" in report
    assert "deletes this workspace's check runs that have no live owner left" in report
    assert "A run that a live process or a slot check lease still holds stays" in report


def test_ticket_updates_go_out_only_as_approved_and_never_stop_harvest():
    """Bug: harvest writes a ticket the operator did not approve, or a ticket write blocks it."""
    summary = (ROOT / "src/skills/execute-plan/task-summary.md").read_text()
    proposal = summary.split("## Ticket updates", 1)[1].split("\n## ", 1)[0]
    assert "No answer means none." in proposal and "A proposal is not consent." in proposal
    assert "last-update time" in proposal and "unverified" in proposal
    assert "[ticket updates](ticket-updates.md)" in _section("## 4. The ticket")
    rule = (ROOT / "src/skills/harvest/ticket-updates.md").read_text()
    assert "exactly as approved" in rule and "read it fresh" in rule
    assert "or its items record none, send nothing to that ticket" in rule
    assert "never asks a ticket question" in rule and "never pauses harvest or fails a step" in rule
    assert "closing comment and done status of the session's own merged task" in rule
    assert "It approves no other ticket update." in rule
    assert "goes into the report as a draft" in rule
    for tool in ("claude", "codex"):
        rendered = ROOT / "dist" / tool / "skills/harvest/ticket-updates.md"
        assert rendered.read_text() == rule, tool


def test_the_report_and_recovery_records_precede_cleanup():
    assert SOURCE.index("## 5. The report") < SOURCE.index("## 6. Remove yourself")
    report = _section("## 5. The report")
    assert "private result log is delivery" in report
    assert "evidence" in report and "checkout" in report
    assert "next step and unanswered questions" in report
