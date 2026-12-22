---
name: cross-tool-review
description: "Check plans, guided diffs or final candidates with pinned reviewers. Verify findings."
---

# Cross-tool review

Reviews are advisory. Always run the plan check at spine step 3 and the guided diff check at step 6. Only the final review is optional, per `end_reviewer.enabled`. No review is needed to push. Follow [tests and security](../deliver/SKILL.md#2-tests-and-security) for the two quality stops.

## Independent proof

Every change needs independent testing by support. Have support repeat the worker's real user path and a failing control on the same revision. A review command that can only read files cannot prove execution. Use an authorized [proof session](../plot-session/manage.md#proof-sessions) for checks the reviewer cannot run.

## Result boundary

Each call runs a fresh review. Check that the previous process exited before retrying. Do not retry a refusal or send private data to an unapproved provider. A missing reviewer, bad response or timeout means no verdict and does not count. Continue testing.

A low score or `reviewer_passed: false` is an opinion and alone starts no new round. Check each scenario against actual test evidence. Report skipped, missing and unverifiable tests as unrun.

## Procedure

1. Run `slop spine explain` in the primary worktree. Check the support role and final reviewer. Keep the same worktree as `--cwd`. For multiple repositories, the runner includes all frozen members.
2. Write a compact prompt with the acceptance criteria, scope, concerns and proof routes. Ask for the full [Security Lens](../local-qa/SKILL.md#3-the-break-it-pass), evidence for each finding and the exact status of each scenario. Supply only necessary inputs. Use `--read-dir` only for directories inside the workspace.
3. Check findings against the actual code and reproduce failures. Use `prune` to remove unsupported claims. Record each finding as open, fixed or refuted with evidence. Follow the [security procedure](../deliver/SKILL.md#2-tests-and-security) immediately for any evidenced must-fix. Recheck that specific finding after repair. An ad hoc review reports findings without editing.
4. For a changed candidate repeat affected tests. After the plan check, run at most one support review and one final review per task, each with one pass of fixes. Fix only lost data, a leaked secret, an opened permission or a broken normal case that a run showed. Every other finding is one line under known limits in the pull request. A small fix after the last review gets no new review. The manager, or the operator without one, reads the difference. Review feedback grants no permission to change scope, push, merge or deploy.

## Commands

Use `--mode plan` for the plan in task notes. For a diff, pass the frozen candidate and test guide. Use `--mode security` for a focused check or `--mode end` for the final review. Omit the guide for both. For agy see [agy reviewer](agy.md).

```
slop review run --mode plan --prompt-file "$prompt"
slop review run --mode diff --candidate "$candidate" --guide "$guide" --prompt-file "$prompt"
```
