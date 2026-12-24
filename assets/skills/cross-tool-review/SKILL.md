---
name: cross-tool-review
description: "Check plans, guided diffs or final candidates with pinned reviewers. Verify findings."
---

# Cross-tool review

Reviews are advisory. Always run the plan check at spine step 3 and the guided diff check at step 6. Only the final review is optional, per `end_reviewer.enabled`. No review is needed to push. Follow [tests and security](../deliver/SKILL.md#2-tests-and-security) for the two quality stops.

## Independent proof

Every change needs independent testing by support. Have support repeat the worker's real user path and a failing control on the same revision. A review command that can only read files cannot prove execution. Use an authorized [proof session](../plot-session/manage.md#proof-sessions) for checks the reviewer cannot run.

The runner asks for a free test first in every diff check. Support uses the running product as its user would, chooses its own inputs and tries to break it before it opens the guide or the diff. It reports this as scenario `free_test`.

A change that a user can see, or that changes an AI reply, waits until support has really used the running product. Do not call it ready or merge it while `free_test` is missing or `could_not_run`. Make the product reachable and run support again. When support still cannot reach it, start one proof session for the free test alone. Its result on the same candidate then counts as the free test, and you record it in your notes. If that fails too, mail your manager, or ask the operator when you have none, and wait. Documentation and other changes with no observable behavior never wait. Their plan says exactly `Live check: none: no observable behavior`. This is the one exception to advisory reviews.

## Result boundary

Each call runs a fresh review. Check that the previous process exited before retrying. Do not retry a refusal or send private data to an unapproved provider. Only the cause `safety_stop` allows one more run, by hand with another approved model as `--model <model> --effort high`. Then stop. A missing reviewer, bad response, timeout or free test that could not run means no verdict and does not count. Continue testing.

A low score or `reviewer_passed: false` is an opinion and alone starts no new round. Check each scenario against actual test evidence. Report skipped, missing and unverifiable tests as unrun.

## Procedure

1. Run `slop spine explain` in the primary worktree. Check the support role and final reviewer. Keep the same worktree as `--cwd`. For multiple repositories, the runner includes all frozen members.
2. A reviewer has 30 minutes, is told so and builds nothing. Build the frozen candidate first, name each finished program by its absolute path in the request and leave it unchanged until the review ends. Choose scenarios that each end within 5 minutes. For a diff write only the goal and how to start and reach the product, without rules, known limits or examples. Put the rest in the guide. For other modes write a compact prompt with the acceptance criteria, scope, concerns and proof routes. In both ask for the full [Security Lens](../local-qa/SKILL.md#3-the-break-it-pass), evidence for each finding and the exact status of each scenario. Supply only necessary inputs. Use `--read-dir` only for directories inside the workspace.
3. Check findings against the actual code and reproduce failures. Try each free test finding on the change and on main. Sort it as worse than main, also on main or criticism, and report how many you could not reproduce. Use `prune` to remove unsupported claims. Record each finding as open, fixed or refuted with evidence. Follow the [security procedure](../deliver/SKILL.md#2-tests-and-security) immediately for any evidenced must-fix. Recheck that specific finding after repair. An ad hoc review reports findings without editing.
4. For a changed candidate repeat affected tests. The program allows two reviews per stage (plan, support, final), a limit and not a target, each with one pass of fixes. The second support or final review sees only the repair, so name its findings in the guide, for a final review in the prompt. When no reviewer starts, do the printed next step. Only the operator allows one more. Take a press as the `one_more_review` line says, or add `--allowed-by` with the operator's words. Fix only lost data, a leaked secret, an opened permission or a broken normal case that a run showed. Every other finding is one line under known limits in the pull request. The manager, or the operator without one, reads the last difference. Review feedback grants no permission to change scope, push, merge or deploy.

## Commands

Use `--mode security` for a focused check or `--mode end` for the final review. Omit the guide for both. For agy see [agy reviewer](agy.md).

```
slop review run --mode plan --prompt-file "$prompt"
slop review run --mode diff --candidate "$candidate" --guide "$guide" --prompt-file "$prompt"
```
