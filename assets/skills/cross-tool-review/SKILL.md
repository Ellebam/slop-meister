---
name: cross-tool-review
description: "Check plans, guided diffs or final candidates with pinned reviewers. Verify findings."
---

# Cross-tool review

Reviews are advisory. Always run the plan check at spine step 3 and the guided diff check with independent testing at step 6. Only the final review is optional. The setting `end_reviewer.enabled` controls that review alone. No review, label or exception is needed to push. Follow [tests and security](../deliver/SKILL.md#2-tests-and-security) for the two quality stops. Keep existing access, consent and sandbox limits.

## Independent proof

Every change needs independent testing by support. Use the pinned support role for both checks. Have support repeat the worker's real user path and a failing control on the same revision. Keep both results. A review command that can only read files cannot prove execution. Use an authorized [proof session](../plot-session/manage.md#proof-sessions) for checks the reviewer cannot run. Report any remaining gap before handoff.

The runner asks for a free test first in every diff check. Support uses the running product as its user would, chooses its own inputs and tries to break it before it opens the guide or the diff. It reports this as scenario `free_test`.

A change that a user can see, or that changes an AI reply, waits until support has really used the running product. Do not call it ready or merge it while `free_test` is missing or `could_not_run`. Make the product reachable and run support again. When support still cannot reach it, start one proof session for the free test alone. Its result on the same candidate then counts as the free test, and you record it in your notes. If that fails too, mail your manager, or ask the operator when you have none, and wait. Documentation and other changes with no observable behavior never wait. Their plan says exactly `Live check: none: no observable behavior`. This is the one exception to advisory reviews. It never stops a push.

## Result boundary

Each call runs a fresh review. Check that the previous process exited before retrying. Do not retry a refusal or send private data to an unapproved provider. Only the cause `safety_stop` allows one more run by hand, of the same review with another approved model. Then stop, whatever it returns. Its result names the model and keeps the `first_stop`. A missing reviewer, bad response or timeout means no verdict. State that plainly and continue testing.

The runner checks the observed model, effort and review subject. Keep the sanitized output in private scratch if needed. Read `reviewer_passed` as the reviewer’s opinion. Check each scenario against actual test evidence. A reviewer's assertion cannot establish a test pass or failure. Report skipped, missing and unverifiable tests as unrun. A required command that fails in setup is a failure.

## Procedure

1. Run `slop spine explain` in the primary worktree. Check the selected support role and any requested final reviewer. Use the approved route only. Keep the same worktree as `--cwd`. For multiple repositories, the runner includes all frozen members.
2. For a diff write only the goal and how to start and reach the product, without rules, known limits or examples. Put the rest in the guide. For other modes write a compact prompt with the acceptance criteria, scope, concerns and proof routes. In both cases ask there for the full [Security Lens](../local-qa/SKILL.md#3-the-break-it-pass), evidence for each finding and the exact status of each scenario. Supply only necessary inputs. Use `--read-dir` only for directories inside the workspace.
3. Check findings against the actual code and reproduce failures. Try each free test finding on the change and on main. Sort it as worse than main, also on main or criticism, and report how many you could not reproduce. Use `prune` to remove unsupported claims. Record each finding as open, fixed or refuted with evidence. Follow the [security procedure](../deliver/SKILL.md#2-tests-and-security) immediately for any evidenced must-fix. Recheck that specific finding after repair. An ad hoc review reports findings without editing.
4. For a changed candidate repeat affected tests. Review feedback grants no permission to change scope, push, merge or deploy.

## Commands

Use `--mode plan` for the plan in task notes. For a diff, pass the frozen candidate and test guide. Use `--mode security` for a focused check or `--mode end` for an optional final opinion. Omit the guide for these two modes. The last line is the run after a safety stop. See [agy reviewer](agy.md) for a requested agy review.

```
slop review run --mode plan --prompt-file "$prompt"
slop review run --mode diff --candidate "$candidate" --guide "$guide" --prompt-file "$prompt"
slop review run --mode end --candidate "$candidate" --prompt-file "$prompt" --model <model> --effort high
```
