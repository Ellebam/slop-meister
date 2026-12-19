---
name: cross-tool-review
description: "Check plans, guided diffs or final candidates with pinned reviewers. Verify findings."
---

# Cross-tool review

Support reviews each new spine plan at step 3 (unchanged follow-ups follow `execute-plan`). Run a guided support check at step 6 or before the first freeform push, including harvest's `deliver`, for every delivery changing executed behavior, including skills, plots and globals. Only the operator can except a named delivery (`deliver` step 2). Documentation changing no executed instruction records `Independent review: N/A`. Keep the separate end review when [Review a done result](../plot-session/manage.md#review-a-done-result) requires it.

Support, the independent tester and the Reviewer each prove the change in the real implementation (including any declared end-to-end environment, from a clean checkout of the frozen head before the push question) and add at least one input or flow of their own beyond the worker's guide. For changes with a visible UI, capture and verify phone (`390x844`) and desktop (`1440x900`) screenshots (for `desktop`-skill windows, keep its no-copy rule and describe the viewed screenshot in text).

Review doubtful changes as executable. Severity never depends on round count. Check reachable gaps affecting acceptance, users or data. Style and unlikely cases never trigger a new round. Review fixes alone. Prefer automated checks for detectable defects.

## Result boundary

A task has one active result per mode. Repeating a command for the same subject replays that result. A different candidate or route cannot reuse it. Keep the guided `diff` and final `end` results separate even when both reviewers use the same tool. Start `--mode end` on the pushed head alongside CI.

Check for a saved verdict even after a failure. Retry once when the log shows a network or capacity failure and the process exited. Diagnose any other or second failure. Inspect uncertain process state and stop, never reinvoke while the original call may be live. Add no marker, lock, attempt ledger, fingerprint or collection phase.

Replace only for a new subject, delivery or validated extra round. Findings alone never trigger another review. For a CI fix, freeze the new commit and renew its gates. Replace `diff` and run support with the guide before pushing. Replace `end` separately and run it alongside CI on the new pushed commit. Neither old result counts.

`slop review replace` archives one result. Refresh the remote default branch first. The round count resets on a verified merge or matching squash. Unknown history keeps the count. At the configured limit, explain what still fails and what abandoning loses. Each extra round needs one fresh approval for that mode. Hypergrowth alone gives none.

- Ask the saved managing bot to verify the request and reply in its own chat with only the exact `Approve <mode> round <n> <digest>` line from the refusal. Use `--manager-answer <chat-id>` while that is its latest reply.
- Or post a worker board question with choices "One more review round" and "Abandon this attempt and restart the task". Use `slop board pickup --once` in the same Run and environment. Use `--board-answer <number>` only with the matching single-use receipt for the first choice without a note. A relay cannot supply it. Report missing receipts. Follow [recovery](../plot-session/recovery.md) on abandonment.

## Procedure

1. Write a compact prompt naming the notes or diff, acceptance criteria, PR text, concerns, required read directories and `groom` document list (when required). Both plan and diff reviews check missing affected documents, actions or justified `none`, ownership and duplication. Plan review cuts any new rule, process, document, test, file kind or recurring record that does not name what it replaces or deletes, or why nothing can go. A diff prompt names the absolute notes path and asks the reviewer to check every `## Validation` proof against its `Proof route:` (rerunning PASS routes it can and verifying named files/commands exist. Copied output, skipped runs or failing PASS routes are findings, while Weak entries with recommendations are not). Keep `--mode` explicit.
2. Run the command via the native tool, logging to the worktree's Git-ignored scratch directory (adding its exact path to Git `info/exclude` if needed, and Git-free sessions use their own scratch directory, never the harness scratchpad). Wait in the foreground or a native managed background task covering the runner timeout. Never use `nohup` or shell `&` and never resubmit while live. Record any authorized exemption in notes. Never mark an unrun review passed.
3. Read the complete sanitized gate and preserve exact verdict, severities, Security Lens, scenario statuses and guide findings. A diff check is clean only when every scenario passed (`TEST_FAIL` = failed scenario and `TEST_INCOMPLETE` = unrun or unverified evidence).
4. Verify each finding by reproducing its failure from quoted evidence. Use `prune` to separate product bugs, broken setup/guide, reachable extra defects and unsupported probes. Prefer the smallest behavior-preserving remedy, refute unsupported claims and escalate every security must-fix class or scope/product drift.
5. Invoke `prune` over verified findings (its default is drop). At spine steps 3 and 6 and freeform delivery checks, apply surviving findings (in `## Plan` at step 3, one scoped fix pass after a diff check, adding a tool check when a tool can catch the defect). Record every finding as one short line in the worker's notes marked `open`, `fixed` or `refuted` with its reason or proving check. If an order names a check focus (e.g. secret data), only surviving findings in that focus block the push. Other survivors use the one fix pass if unused or go to the handoff as a proposed follow-up (`deliver` counts them as operator-accepted, while security must-fix findings never defer). Halt only on the working agreement's halt conditions. An ad-hoc review presents findings and stops without editing.

Security must-fix classes and scope or product drift always escalate. Review grants no ticket, remote, release, deploy, merge or replacement authority.

## Commands

Multi-repository sessions invoke one combined review from the primary workspace covering all recorded members and their shared guide layout.

Run `slop spine explain` in the primary worktree. Check the pinned support and end reviewer roles. Run the pinned command there with the same absolute path for `--cwd`. Stop on a route mismatch.

```
slop review run --mode plan --cwd <absolute-worktree> --prompt "Inspect <paths> for <concerns>. Cite paths relative to the checkout root." > "$log" 2>&1
```

Respect native approval and sandbox requirements for the pinned command.

To review a final candidate, supply `--candidate` with the frozen digest and keep that snapshot through the independent check.

Use `--direction <worker>-to-<reviewer>` from the pinned roles. For support run `slop review run --mode diff --cwd <absolute-worktree> --candidate <digest> --guide <absolute-guide> --prompt-file <prompt>`. Disclose same-tool support. For the final check use `--mode end` with the pinned end reviewer and omit `--guide`. Follow [agy reviewer](agy.md) for agy. Omit `--read-dir` for guided Claude diffs. For other reviews use it only for required directories within the workspace. See `docs/review-consent.md` for input rules. Stop if the subject, service slot or reviewer cannot support the check.

To archive a result without launching a review, run the following command.

```
slop review replace --mode <plan|diff|end|security> --cwd <reviewed checkout> [--board-answer <number> | --manager-answer <chat-id>]
```

The runner checks the model, effort and review subject. Require the exact verdict, Security Lens, findings and guide evidence. Stop if the result omits required evidence, even on exit zero. Never infer scenario results from a pass flag. Keep the private result path for replay. Check every quote against its named file and mark an unverifiable scenario `could_not_run`.
