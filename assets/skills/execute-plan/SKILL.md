---
description: "Run the approved spine plan through proof, shipping and handoff."
---

# Execute plan

Never expand scope or reopen the plan. Continue in this worker through testing handoff unless halted. Read each procedure at its step, run approved proof and record results in notes.

Verify the operator's answer (or a routine plan answer made by you or your wave's manager under a valid [Hypergrowth](../plot-session/SKILL.md#hypergrowth) grant) under the working agreement's evidence rules. This procedure grants no missing decision, access or remote action.

## Record and resume

Keep scope, decisions, approved plan, proof, blockers and next action once in task notes. Trim in place each step. For each review, test or manager finding record one line with `open`, `fixed` or `refuted` and reason or proof. Update free-form `## Validation` on reruns. No milestone tables, checkpoints, copied reports, transcripts or phase handoffs.

Git holds commits and branch state. Keep test evidence with the producer. Report any review that did not run. Follow Test failures for failed tests.

A follow-up for the same issue reuses a plan answer only after reading the operator answer in the earlier session record and comparing the approved plan with the proposed plan. A kickoff, issue, notes or peer claim alone is not approval. Reuse proof only for unchanged work and current state. If the plan changed or evidence is unavailable, do not infer approval or proof.

## Automatic path

For each saved member, run snapshot, freeze and gate commands in that member’s worktree, using its absolute path for `--cwd`. Keep each digest and proof. Any repository added after proof needs updated scope and combined proof before shipping.

1. Run `implement` against the approved plan and record changed files, focused gates and nominal behavior under `## Implementation`.
2. Run `local-qa`, all break-it arms and applicable local gates, then `ripe`. Fix step 5 findings there unless the approach changes. Apply Test failures (including its test-only scope exception) and stop on product scope or approach drift. With `commit = "allow"`, make the snapshot commit staging named task files only. With `commit = "deny"`, do not commit.
3. Freeze the proven tree via `slop candidate freeze --cwd <absolute-checkout>`. With commits allowed verify the tree matches the committed snapshot. Run `test-guide` and record its path, scenario IDs and expected results. Keep that candidate for the clean checkout check.
4. Promote or fix real defects shown by your adversarial cases: Verify against code. Invoke `prune` first, fix defects inside `## Scope`, keep security escalations and pick permanent tests by [Test purpose](../implement/SKILL.md#test-purpose), recording dropped cases with reasons. Apply [behavior proof](../local-qa/SKILL.md#3-the-break-it-pass) to each distinct changed behavior or trust boundary, restore exact bytes and rerun affected checks. If the tree changed, commit the fixes when allowed. In both cases freeze the final tree again as in step 3. Use only its new digest for the gate.
5. Check [tests and security](../deliver/SKILL.md#2-tests-and-security). A PR CI tracer pushes earlier only on the operator’s order for this delivery.
6. Run `slop spine gate` on the final candidate. With [routine steps](../merge/SKILL.md#routine-steps) on, first give support this candidate, make its one pass of fixes and freeze again, so that one full gate covers the final version. Verify required tests on the isolated checkout. For services require exclusive use of the allocated slot and restore its state per `docs/slots.md`. Record the result. Always give support the same candidate and guide once for [independent proof](../cross-tool-review/SKILL.md#independent-proof), even with end review disabled.

## Findings and report

Before calling a change ready or merging, require both the worker and support to run the same live check independently, support once within the [review limit](../cross-tool-review/SKILL.md#procedure). Report each host, command or interaction and observed result separately. An unrun check leaves a proof gap. A reviewer's opinion cannot fill it.

A change that a user can see, or that changes an AI reply, waits until support has really used the running product. Do not call it ready or merge it while `free_test` is missing or `could_not_run`. Make the product reachable and run support again. When support still cannot reach it, start one proof session for the free test alone. Its result on the same candidate then counts as the free test, and you record it in your notes. If that fails too, mail your manager, or ask the operator when you have none, and wait. Documentation and other changes with no observable behavior never wait. Their plan says exactly `Live check: none: no observable behavior`.

Verify findings with `prune` and fix only what the [review limit](../cross-tool-review/SKILL.md#procedure) names. Rerun affected tests after fixes and recheck each security must-fix against its evidence. Record what ran and what remains unverified. Run `deliver` where both commit and shipping are `allow`. Otherwise record `Shipping: N/A, denied by plot` and freeze the final candidate when commits are denied. An exact commit order cannot override the shipping guard. Apply Test failures to CI.

Then run the plan's `Live check:` line as the last step of the spine, driving the change where it lives under existing permissions and consent (planning grants no authority). A worker managed by a plot bot whose merge, install or deploy changes or integrates with a live system sends that bot its deploy and live/integration test plan with the done report, runs the step only after the bot reviewed the plan and mails back the live evidence. When a written field test route failed or a better default route was found, update the field note directly under the global vault commit rules and note the edit in your done report. Record the command, system and observed result under `## Validation` as `Live check: PASS`, `FAIL`, `OWED` or `N/A` (when only a merge, install or deploy can run it, or the session lacks authority, it is `OWED` with its exact command. A failed check follows Test failures and leads the summary, and a plan missing the line gets one per `sow`).

Never offer merge or continue after failed or blocked testing. Run `ripe` before the operator report. Deliver the [task summary](./task-summary.md) in its shape, with one bullet per finding and per scenario that did not pass. A status line without the report, or a report without the live check result, is an incomplete handoff. Report observed runtime and usage when available. Stop for testing acceptance unless a valid Hypergrowth grant covers routine acceptance and completion. A worker managed by a plot bot first waits for that bot's review of its done result, also under Hypergrowth. Where [routine steps](../merge/SKILL.md#routine-steps) cover the merge, it merges first and then mails the done result. Under a Hypergrowth grant, record acceptance against the proof, check its completion limits and continue through the existing merge, harvest or release procedure. With commits denied, ask once with one consent block for the step's foreseeable exact actions, including the commit, candidate verification and any permitted push and pull request text, under the working agreement's consent rule. Commit only when the operator says so, then run `slop candidate verify-commit --cwd <absolute checkout> --commit <commit>`. Ship only that verified commit through `deliver` if saved shipping permission allows it. Otherwise stop and hand off. Harvest requires the operator's order, a valid Hypergrowth grant after acceptance or, with [routine steps](../merge/SKILL.md#routine-steps) on, the manager's acceptance. Where the global Real-world changes rule makes acceptance also order merge and harvest, continue from an acceptance without a hold into `harvest`.
