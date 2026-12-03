"""The fixed entry retries only its task run and never repeats a failed attempt."""

from tests.support.ci_rerun import invoke, world


def test_runs_on_the_recorded_push_branch_belong_to_a_suffixed_worktree(tmp_path):
    """Bug: a worktree pushing to its merge request branch cannot retry that branch's runs."""
    result, writes = invoke(world(tmp_path, "github", name="task-2"))
    assert result.returncode == 0, result.stderr
    assert len(writes) == 1
