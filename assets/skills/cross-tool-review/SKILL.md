---
name: cross-tool-review
description: Independent review by the other tool, automatically at spine steps 3 and 6 and before a freeform delivery's push, or explicitly for an ad-hoc review. Verify and prune the findings.
---

# Cross-tool review

The other tool reviews the plan or proved diff like a colleague's pull request, running what it needs in the real implementation and changing nothing. Review every new spine plan at step 3 (unchanged follow-ups follow `execute-plan`). Run one diff check for every delivery changing executed behavior (including skills, plots and globals) at spine step 6 and in freeform before first push (including harvest's `deliver`), unless the operator excepts that named delivery (`deliver` step 2). When [Review a done result](../plot-session/manage.md#review-a-done-result) also requires a separate end review with CI, keep both diff reviews, start the end review on the pushed head when CI starts, and replace that old head's end review under the round cap below if CI forces a new commit. Documentation-only work changing no executed instruction records `Independent review: N/A`.

Support, the independent tester and the Reviewer each prove the change in the real implementation (including any declared end-to-end environment, from a clean checkout of the frozen head before the push question) and add at least one input or flow of their own beyond the worker's guide. For changes with a visible UI, capture and verify phone (`390x844`) and desktop (`1440x900`) screenshots (for `desktop`-skill windows, keep its no-copy rule and describe the viewed screenshot in text).

Reviews stay short and end: check real gaps and bugs affecting acceptance, users or data. Minor style points and unlikely edge cases never start another fix round, and reviewing a fix checks only that fix. Fix tool-catchable defects by adding that tool check instead of rule text.

## Result boundary

One completed result exists per canonical subject, launcher-confirmed task identity and mode. Repeating a command replays that result even if prompt, direction or model changed. A candidate-bound result replays only that candidate identity and blocks substitution. A separate launched phase has its own launcher task and result.

Check for a saved verdict even after a failure. Retry once when the log shows a network or capacity failure and the process exited. Diagnose any other or second failure. Inspect uncertain process state and stop, never reinvoke while the original call may be live. Add no marker, lock, attempt ledger, fingerprint or collection phase.

Replace a result only on operator order or for a new subject or delivery, never from findings alone or to recheck a fix pass. `slop review replace` archives the result, counts rounds per mode and delivery (agy apart per [agy reviewer](agy.md), keeping the count on a squash merge or Git error) and enforces the pinned cap. An additional round needs a verified operator answer and its matching single-use pickup receipt. If pickup produced no receipt, stop and report the missing receipt. Never write one yourself. On refusal, the worker posts its own exact-action consent question and uses `slop board pickup --once` in that same Run and environment. A manager relay cannot supply the receipt. Name what still fails and what abandoning loses, with choices "One more review round" and "Abandon this attempt and restart the task" (abandon via [recovery](../plot-session/recovery.md)). No manager, bot or Hypergrowth grant may open round 3 alone. Each valid receipt opens at most one round. The operator’s actual answer decides whether to proceed.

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

When specifying `--direction` use `<worker>-to-<reviewer>` from the pinned roles. Use same-tool pairs or the [agy reviewer](agy.md) only when requested. For the diff, run `slop review run --mode diff --cwd <absolute-worktree> --candidate <digest> --guide <absolute-guide> --prompt-file <prompt>`. Use `--read-dir` only for required directories within the workspace. Stop if the subject, service slot or reviewer cannot support the guide.

Exact replacement (archives the result, launches nothing):

```
slop review replace --mode <plan|diff> --cwd <reviewed checkout> [--board-answer <number>]
```

The runner checks the model, effort and review subject. Require the exact verdict, Security Lens, findings and guide evidence. Stop if the result omits required evidence, even on exit zero. Never infer scenario results from a pass flag. Keep the private result path for replay. Check every quote against its named file and mark an unverifiable scenario `could_not_run`.
