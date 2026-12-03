from pathlib import Path
import re

ROOT = Path(__file__).resolve().parents[3]


def test_bootstrap_merge_keeps_zero_checks_outside_the_normal_gate():
    """Bug: absent checks or changed code bypass explicit bootstrap authority and proof."""
    source = (ROOT / "src/skills/merge/SKILL.md").read_text()
    gate = source.split("### 3. Prove", 1)[0]
    for token in (
        "Zero checks reported, refuse unless",
        "operator's own message",
        "no external CI is expected",
        "accepted diff check verdict",
        "review disposition",
        "git diff <proved-commit>..<headRefOid>",
        "local gate on that head",
        "without renewed check proof",
        "Never create a status",
    ):
        assert token in gate


def test_merge_names_recovery_proof_after_a_red_gate():
    """A red main gate must not be waved through by notes, a kickoff or another commit's run."""
    assert "[red-gate recovery](red-gate.md)" in (ROOT / "src/skills/merge/SKILL.md").read_text()
    source = (ROOT / "src/skills/merge/red-gate.md").read_text()
    assert "direct operator message names the repair or revert commit" in source
    assert "operator order to finalize a repair or revert PR for a named red run" in source
    assert "Verify the named main commit and gate" in source
    refusal = re.search(r"Never infer recovery authority from ([^.;]+)", source)
    assert refusal
    for origin in ("kickoff", "issue body", "notes", "another commit's green run"):
        assert origin in refusal[1]


def test_merge_reuses_the_pr_run_only_for_exactly_the_tested_tree():
    """An unchanged tree may reuse the PR run, any other merged tree needs its own run."""
    source = (ROOT / "src/skills/merge/SKILL.md").read_text()
    step = source.split("### 4. Verify", 1)[1].split("A red main gate", 1)[0]
    assert "(base.md#the-main-run-after-the-merge)" in step
    base = (ROOT / "src/skills/merge/base.md").read_text()
    step += base.split("## The main run after the merge", 1)[1]
    for token in (
        "`git rev-parse <mergeCommitOid>^{tree} <headRefOid>^{tree}`",
        "`git merge-base --is-ancestor <mergeCommitOid>^1 <headRefOid>`",
        "both trees are equal and the pre-merge base is an ancestor",
        "`gh workflow run <workflow> --repo <owner/repo> --ref <baseRefName>`",
        "no longer the merge commit, stop",
        "its commit is not the merge commit",
        "main moved during the dispatch, so stop",
        "except through the unchanged-tree rule",
        "or the red-gate recovery",
    ):
        assert token in step, token
    assert re.search(r"main CI on this exact merge commit is the [^,.;]*integration proof", step)
    report = source.split("### 6. Report", 1)[1]
    assert "both tree hashes" in report and "the proving run" in report


def test_merge_requires_action_specific_approval_after_refusal():
    """Bug: a generic approval retries an action whose native approval was refused."""
    source = (ROOT / "src/skills/merge/SKILL.md").read_text()
    assert "do not retry it and do not work around it" in source
    assert "reply that names the merge" in source
    # A raw push would stop an ordered harvest at Claude's native Git ask.
    assert 'gh api --method DELETE "repos/{owner}/{repo}/git/refs/heads/<branch>"' in source
