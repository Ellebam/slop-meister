# Diverged base

This applies when merge step 3 finds a `diverged` head, and when step 4 needs a main run.

## The same file on both sides

The block reads the files that the head and the base each changed since the branch point, from two GitHub comparisons. A rename counts under both names. The block refuses and prints the shared files when both lists name one file. It also refuses when a list fails or reaches GitHub's limit of 300 files, because a cut list proves nothing.

After this refusal, the session that owns the branch merges the base into it with a merge commit, delivers the result and waits for green CI on the new head. Then run `merge` again from step 1. The new head contains the base, so its comparison is `ahead`. A session that merges another session's branch reports the refusal to that owner and leaves the branch unchanged.

Sides that changed different files need no refresh. Main CI on the merge commit proves their combination.

## Slopmeister merge tree

For Slopmeister only, check the diverged merge tree before merging. The detached checkout shares objects with the caller. Check that quality sees the same merge base via `origin/HEAD`. After interruption inspect the scratch path in `git worktree list` before cleanup. Use the trusted, pinned `slop` binary for both checks. Main CI remains the final proof.

The head pin closes head races. The repository's account tier cannot make the base comparison and merge atomic. Do not bypass branch protection or force a merge.

## The main run after the merge

This is the route of [merge step 4](SKILL.md#4-verify-the-merge-and-its-integration-check) when the pull request run did not test the merged tree.

Find the project's configured gate with `gh run list --repo <owner/repo> --branch <baseRefName> --commit <mergeCommitOid>`. When none is listed, read again after about thirty seconds, because a push-triggered run can register late. When still none is listed, confirm with `git ls-remote origin refs/heads/<baseRefName>` that the base tip is the merge commit, then dispatch the pull request run's workflow once with `gh workflow run <workflow> --repo <owner/repo> --ref <baseRefName>`. When the base tip is no longer the merge commit, stop and report, because a dispatch would test a later commit. Find the dispatched run with `gh run list --repo <owner/repo> --workflow <workflow> --event workflow_dispatch`, and when its commit is not the merge commit, main moved during the dispatch, so stop and report the same way. Watch the run with `gh run watch <run-id> --repo <owner/repo> --exit-status`. Require a successful terminal gate. Missing or pending runs are unproven, wait and inspect again.
