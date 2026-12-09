"""Execute the delivered merge step without credentials or a route to a real repository."""

import json
import re
import shutil
import subprocess

import pytest

from tests.integration.render.helpers import (
    HEAD,
    PR,
    ROOT,
    git,
    merge_environment,
    merge_subject,
    run_gate,
)
from tests.integration.render.helpers import gate as gate


def assert_refused(gate, result, calls, reason):
    assert result.returncode != 0, result.stdout
    assert "MERGE REFUSED: " + reason in result.stderr, result.stderr
    assert not (gate["root"] / "merged").exists()
    assert not any(call[:2] == ["pr", "merge"] for call in calls)


@pytest.mark.parametrize("comparison", ("ahead", "identical", "diverged"))
@pytest.mark.parametrize("review", ("PASS", "N/A"))
def test_green_mergeable_head_merges_once_without_branch_refresh(gate, comparison, review):
    pr = dict(PR, body=f"Independent review: {review} - satisfied")
    result, calls = run_gate(gate, snapshots=[pr], comparison=comparison)
    assert result.returncode == 0, result.stderr
    assert (gate["root"] / "merged").read_text() == HEAD
    lists = 2 if comparison == "diverged" else 0
    assert [call[:2] for call in calls] == [
        ["pr", "view"],
        *[["api", "--hostname"]] * (1 + lists),
        ["pr", "merge"],
    ]


@pytest.mark.parametrize("gate", ("bash", "zsh"), indirect=True)
def test_diverged_head_is_refused_when_both_sides_changed_the_same_file(gate):
    """Only such a pair needs the branch updated from the base and CI again."""
    ours, theirs = ["docs/a.md", "src/both.py", "src/moved.py"], ["src/moved.py", "src/both.py"]
    result, calls = run_gate(gate, ours=ours, theirs=theirs)
    assert_refused(gate, result, calls, "both sides changed the files above")
    assert result.stdout.split() == ["src/both.py", "src/moved.py"]


def test_diverged_head_is_refused_when_the_overlap_check_itself_fails(gate):
    """A comparison that did not run must not read as two sides that share no file."""
    tool = gate["root"] / "bin/awk"
    tool.write_text('#!/bin/sh\ncase "$*" in *seen*) exit 1 ;; esac\nexec /usr/bin/awk "$@"\n')
    tool.chmod(0o700)
    result, calls = run_gate(gate, ours=["src/both.py"], theirs=["src/both.py"])
    assert_refused(gate, result, calls, "overlap check failed")


@pytest.mark.parametrize("count,complete", ((299, True), (300, False)))
def test_the_real_name_filter_fails_on_a_list_that_reached_the_limit(count, complete):
    """The stand-in applies its own limit, so only the rendered filter proves the boundary."""
    if shutil.which("jq") is None:
        pytest.skip("jq is not on the test command PATH.")
    skill = (ROOT / "dist/codex/skills/merge/SKILL.md").read_text()
    query = re.search(r"merge_names='([^']+)'", skill).group(1)
    files = [dict(filename=f"docs/{n:03}.md") for n in range(count - 1)]
    files.append(dict(filename="src/new.py", previous_filename="src/old.py"))
    names = subprocess.run(
        ["jq", "-r", query], input=json.dumps(dict(files=files)), capture_output=True, text=True
    )
    if complete:
        assert names.returncode == 0 and len(names.stdout.split()) == count + 1, names.stderr
    else:
        assert names.returncode != 0 and names.stdout == "", names.stdout[:300]
        assert "file list reached the limit" in names.stderr


@pytest.mark.parametrize(
    "changes",
    (
        dict(failure="ours"),
        dict(failure="theirs"),
        dict(theirs=[f"docs/{n}.md" for n in range(300)]),
    ),
)
def test_diverged_head_is_refused_without_both_complete_file_lists(gate, changes):
    """A failed or cut list must not read as two sides that share no file."""
    result, calls = run_gate(gate, **changes)
    assert calls[-1][:2] == ["api", "--hostname"]
    assert_refused(gate, result, calls, "changed file lists are unavailable or too long")


@pytest.mark.parametrize(
    "comparison,reason",
    (
        ("behind", "checked head is behind the base"),
        ("unknown", "base comparison status is unknown or unsupported"),
        ("", "base comparison status is unknown or unsupported"),
    ),
)
def test_refused_comparison_cannot_fall_through_to_merge(gate, comparison, reason):
    result, calls = run_gate(gate, comparison=comparison)
    assert calls[-1][:2] == ["api", "--hostname"]
    assert_refused(gate, result, calls, reason)


@pytest.mark.parametrize(
    "failure,reason",
    (("view", "PR snapshot read failed"), ("compare", "base comparison API failed")),
)
def test_failed_read_cannot_fall_through_to_merge(gate, failure, reason):
    result, calls = run_gate(gate, failure=failure)
    assert calls
    assert_refused(gate, result, calls, reason)


@pytest.mark.parametrize(
    "body",
    (
        "",
        "Independent review: PENDING - owed",
        "Independent review: REVIEW - unresolved",
        "Independent review: PASS",
        "Independent review: PASS - ",
        "Independent review: PASS -  ",
        "Independent review: N/A - \t",
        "Independent review: PASS - first\nIndependent review: N/A - second",
        "Independent review: PASS - first\nIndependent review: REVIEW - second",
    ),
)
def test_review_requires_exactly_one_well_formed_accepted_line(gate, body):
    result, calls = run_gate(gate, snapshots=[dict(PR, body=body)])
    assert calls[0][:2] == ["pr", "view"]
    assert_refused(gate, result, calls, "Independent review requires exactly one PASS or N/A line")


@pytest.mark.parametrize(
    "change",
    (
        {"state": "CLOSED"},
        {"baseRefName": "other"},
        {"headRefOid": "b" * 40},
        {"isCrossRepository": True},
    ),
)
@pytest.mark.parametrize("gate", ("bash", "zsh"), indirect=True)
def test_changed_pr_identity_refuses_before_comparing_or_merging(gate, change):
    result, calls = run_gate(gate, snapshots=[dict(PR, **change)])
    assert len(calls) == 1 and calls[0][:2] == ["pr", "view"]
    assert_refused(gate, result, calls, "PR state, base, head or repository identity changed")


def test_conflicting_head_refuses(gate):
    result, calls = run_gate(gate, snapshots=[dict(PR, mergeable="CONFLICTING")])
    assert len(calls) == 1
    assert_refused(gate, result, calls, "PR is not MERGEABLE")


def test_unknown_mergeability_has_bounded_reads(gate):
    result, calls = run_gate(gate, snapshots=[dict(PR, mergeable="UNKNOWN")])
    assert len(calls) == 3 and all(call[:2] == ["pr", "view"] for call in calls)
    assert_refused(gate, result, calls, "mergeability remains UNKNOWN")


def test_transient_unknown_refreshes_the_whole_snapshot(gate):
    snapshots = [dict(PR, mergeable="UNKNOWN"), dict(PR, body="Independent review: REVIEW - owed")]
    result, calls = run_gate(gate, snapshots=snapshots)
    assert len(calls) == 2
    assert_refused(gate, result, calls, "Independent review requires exactly one PASS or N/A line")


def test_unknown_then_mergeable_can_merge(gate):
    result, calls = run_gate(gate, snapshots=[dict(PR, mergeable="UNKNOWN"), PR])
    assert result.returncode == 0, result.stderr
    assert len(calls) == 6 and (gate["root"] / "merged").read_text() == HEAD


@pytest.mark.parametrize("comparison", ("ahead", "identical", "diverged"))
def test_bootstrap_still_requires_a_head_that_contains_the_base(gate, comparison):
    gate["env"]["merge_proof"] = "bootstrap"
    result, calls = run_gate(gate, comparison=comparison)
    if comparison == "diverged":
        assert_refused(gate, result, calls, "diverged base needs fresh bootstrap proof")
    else:
        assert result.returncode == 0, result.stderr
        assert (gate["root"] / "merged").exists()


@pytest.mark.parametrize(
    "variable",
    (
        "merge_repository",
        "merge_number",
        "merge_base",
        "merge_head",
        "merge_proof",
    ),
)
def test_unset_inputs_fail_before_any_github_call(gate, variable):
    del gate["env"][variable]
    result, calls = run_gate(gate)
    assert not calls
    assert_refused(gate, result, calls, "set " + variable)


def test_invalid_route_fails_before_any_github_call(gate):
    gate["env"]["merge_proof"] = "unproven"
    result, calls = run_gate(gate)
    assert not calls
    assert_refused(gate, result, calls, "proof route must be ci or bootstrap")


@pytest.mark.parametrize("gate", ("bash", "zsh"), indirect=True)
def test_pinned_merge_failure_is_terminal_without_retry(gate):
    result, calls = run_gate(gate, failure="merge")
    assert result.returncode != 0 and "pinned merge failed" in result.stderr
    assert sum(call[:2] == ["pr", "merge"] for call in calls) == 1
    assert not (gate["root"] / "merged").exists()


@pytest.mark.parametrize("gate", ("bash", "zsh"), indirect=True)
def test_pr_body_is_data_even_when_it_contains_shell_commands(gate):
    body = "Summary\n$(touch exposed)\nIndependent review: PASS - `touch exposed`"
    result, _ = run_gate(gate, snapshots=[dict(PR, body=body)])
    assert result.returncode == 0, result.stderr
    assert (gate["root"] / "merged").exists() and not (gate["root"] / "exposed").exists()


@pytest.mark.parametrize(
    "gate,cycle,stale,reason",
    (
        ("bash", True, False, "bin/slopmeister quality failed on merge tree"),
        ("bash", False, True, "bin/slopmeister render --check failed on merge tree"),
        ("bash", False, False, ""),
        ("zsh", False, False, ""),
    ),
    indirect=["gate"],
)
def test_merge_tree_checks_the_combined_tree_before_any_merge(gate, cycle, stale, reason):
    merge_subject(gate, cycle, stale)
    assert git(gate["root"], "rev-parse", "--is-shallow-repository") == "true"
    merge_environment(gate)
    head = gate["env"]["merge_head"]
    for commit in ("main", head):
        git(gate["root"], "checkout", "--detach", commit)
        proof = subprocess.run(["bin/slopmeister", "quality"], cwd=gate["root"], env=gate["env"],
                               capture_output=True, text=True, timeout=30)  # fmt: skip
        assert proof.returncode == 0 and "quality: ok" in proof.stdout, proof.stdout + proof.stderr
    result, calls = run_gate(gate)
    assert not list((gate["root"].parent / "scratch").iterdir())
    if reason:
        assert_refused(gate, result, calls, reason)
        assert ("import_cycle" if cycle else "render") in result.stdout
    else:
        assert result.returncode == 0, result.stdout + result.stderr
        assert "quality: ok" in result.stdout
        assert (gate["root"] / "merged").read_text() == head
        assert sum(call[:2] == ["pr", "merge"] for call in calls) == 1


@pytest.mark.parametrize("comparison", ("ahead", "identical"))
def test_merge_tree_is_skipped_when_the_head_contains_the_base(gate, comparison):
    gate["command"] = gate["project"] + " &&\n" + gate["command"]
    result, calls = run_gate(gate, comparison=comparison)
    assert result.returncode == 0, result.stderr
    assert (gate["root"] / "merged").read_text() == HEAD
    assert len(calls) == 4


def test_merge_tree_checks_work_from_a_repository_subdirectory(gate):
    merge_subject(gate, False, False)
    merge_environment(gate)
    nested = gate["root"] / "nested"
    nested.mkdir()
    gate["root"] = nested
    result, calls = run_gate(gate)
    assert result.returncode == 0, result.stdout + result.stderr
    assert "quality: ok" in result.stdout and "dist/ is up to date" in result.stdout
    assert (nested / "merged").read_text() == gate["env"]["merge_head"]
    assert sum(call[:2] == ["pr", "merge"] for call in calls) == 1



def test_merge_tree_checks_the_branch_range_when_a_pattern_file_exists(gate):
    """Bug: the scratch checkout has no `origin/main`, so the private range check refuses
    every diverged merge on a host with a pattern file."""
    merge_subject(gate, False, False)
    merge_environment(gate)
    patterns = gate["root"].parent / "patterns"
    # Joined here, so the committed tree never holds the term itself.
    patterns.write_text("-".join(("absent", "field", "term")) + "\n")
    patterns.chmod(0o600)
    gate["env"]["SLOPMEISTER_PRIVATE_PATTERNS"] = str(patterns)
    result, calls = run_gate(gate)
    assert result.returncode == 0, result.stdout + result.stderr
    assert "quality: ok" in result.stdout
    assert sum(call[:2] == ["pr", "merge"] for call in calls) == 1

def review_notes(gate, text):
    notes = gate["root"] / "TASK-NOTES.md"
    notes.write_text(text)
    return str(notes)


NOTES_PASS = f"# Task\n\nIndependent review: PASS - other tool, verdict PASS, head {HEAD}\n"
QUOTED = "```text\nIndependent review: PASS - quoted output, head {}\n```\n"
NOTES_REFUSED = "Independent review requires exactly one PASS or N/A line naming the checked head"


@pytest.mark.parametrize("gate", ("bash", "zsh"), indirect=True)
def test_squash_plot_merges_the_pinned_head_with_the_review_line_in_the_notes(gate):
    handoff = (
        QUOTED.format(HEAD) + NOTES_PASS + "- Independent review: PASS - bullet, not counted\n"
    )
    body = gate["root"] / "squash body.txt"
    body.write_text("Add the feature\n")
    gate["env"].update(
        merge_method="squash", merge_review_file=review_notes(gate, handoff),
        merge_body_file=str(body),
    )  # fmt: skip
    result, calls = run_gate(gate, snapshots=[dict(PR, body="Summary without a review line")])
    assert result.returncode == 0, result.stderr
    assert (gate["root"] / "merged").read_text() == HEAD
    assert sum(call[:2] == ["pr", "merge"] for call in calls) == 1
    assert calls[-1] == ["pr", "merge", "7", "--repo", "github.com/owner/subject", "--squash",
                         "--match-head-commit", HEAD, f"--body-file={body}"]  # fmt: skip


@pytest.mark.parametrize(
    "notes,reason",
    (
        (None, "task notes could not be read"),
        ("# Task\n", NOTES_REFUSED),
        (f"Independent review: PENDING - owed, head {HEAD}\n", NOTES_REFUSED),
        (f"Independent review: REVIEW - unresolved, head {HEAD}\n", NOTES_REFUSED),
        (NOTES_PASS + f"Independent review: PENDING - second, head {HEAD}\n", NOTES_REFUSED),
        ("Independent review: PASS - verdict for another commit, head " + "b" * 40 + "\n",
         NOTES_REFUSED),
        (QUOTED.format(HEAD), NOTES_REFUSED),
    ),
)  # fmt: skip
def test_notes_review_route_refuses_without_an_accepted_line_in_the_notes(gate, notes, reason):
    path = review_notes(gate, notes) if notes is not None else str(gate["root"] / "missing.md")
    gate["env"].update(merge_method="squash", merge_review_file=path)
    result, calls = run_gate(gate)
    assert "Independent review: PASS" in PR["body"] and calls[0][:2] == ["pr", "view"]
    assert_refused(gate, result, calls, reason)


def test_unknown_merge_method_fails_before_any_github_call(gate):
    gate["env"]["merge_method"] = "rebase"
    result, calls = run_gate(gate)
    assert not calls
    assert_refused(gate, result, calls, "merge method must be merge or squash")


@pytest.mark.parametrize("gate", ("bash", "zsh"), indirect=True)
@pytest.mark.parametrize("name", ("missing.txt", "body-directory"))
def test_unreadable_merge_body_file_fails_before_any_github_call(gate, name):
    (gate["root"] / "body-directory").mkdir()
    gate["env"].update(merge_method="squash", merge_body_file=str(gate["root"] / name))
    result, calls = run_gate(gate)
    assert not calls
    assert_refused(gate, result, calls, "unreadable body")


def test_rendered_merge_skill_has_no_positional_argument_placeholder():
    """Claude Code replaces $<digit> in a skill body with the words the skill was invoked with."""
    for tool in ("claude", "codex"):
        for path in (ROOT / f"dist/{tool}/skills/merge").glob("*.md"):
            assert not re.search(r"\$\d", path.read_text()), path
