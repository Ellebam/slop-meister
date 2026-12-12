---
name: implement
description: "Implement: execute the plan, write code and tests, run the gates. Spine step 4, after the plan check passes, builds a planned task, or runs once as a scoped fix pass on a step 6 findings list. Not planning and not proving it works."
---

# Implement

Step 4 of the spine. Build the approved plan step by step. Run the tracer bullet's acceptance command immediately after step 1, before editing for later steps. Step 5 supplies the broader behavior proof and break-it pass. A working first slice is not completion.

Both modes use the approved `## Plan` and the working agreement's approval and resume rule.

## Two modes

- Build, the default. Execute the plan's numbered steps, in order.
- Scoped fix pass, run once, only for the surviving findings of a step 6 diff review. That list bounds the edits, one action per item, each with a file, a line and a one-sentence change. Do not extend it, do not touch neighbouring code, do not redo the build. If an item is ambiguous, drop it with that reason. If a fix pass is already recorded there is no second one, stop and tell the operator.

## Test purpose

Admit a permanent test when it protects required behavior or a reachable harmful failure that existing coverage misses. Name the caller or input, observable consequence and coverage gap. Reuse or extend existing coverage first. A bug name or a mutation-sensitive wording pin alone does not justify a test. Keep exploratory controls temporary unless they expose uncovered regression risk.

When changing tests, trace what each affected test protects. Delete or merge overlapping checks when a retained test covers the same failure. Keep distinct critical regressions, not a target test count or a copy of every implementation branch. Record the retained protection for each removed check in the task notes.

Negative tests must establish that the intended stage was reached and assert its diagnostic or preserved state. A generic nonzero exit can hide a missing executable or broken setup. Keep distinct security, data-loss, authority and recovery obligations, render structure, delivery, parity and actual tool-specific behavior. Check a shared instruction's safety obligation once in source. Remove duplicate wording pins and retired-name checks with no consumer.

## Process

### 1. Read

1. The notes file, `## Scope`, `## Plan`, and any findings handed to you.
2. The context documents this plot names for the area.
3. Confirm you are on the expected feature branch and the working tree is what you expect. Unexpected uncommitted work means ask before proceeding.
4. Read every file you are about to change. For new files, read the pattern reference the plan names.

### 2. Build

Follow the plan's steps in order. For each of them.

Finish step 1 by running its acceptance command through the actual consumer. Record the command and observed result. A failed acceptance shows that the product did not meet the expected result. Diagnose and fix that slice within scope before any later-step implementation. An acceptance is blocked when an external prerequisite prevents it from running or proving that result. Record the blocking prerequisite, evidence and dependent steps, then ask once through the existing operator route. While the answer is pending, continue only approved later steps that do not depend on the blocked acceptance. Keep dependent steps blocked. Silence is not approval, and a blocked acceptance is not a pass. Required proof remains owed. If the approach or scope must change, use the existing halt. This applies to single-repository and multi-repository spines alike.

- Deliver the approved user result with the smallest runnable path first. Add permanent machinery only when that result requires it. Before retiring shared machinery, drive each affected existing capability through its replacement, including its approval boundary.
- Test-first. Apply Test purpose above before writing the test `## Plan` named. Run it before the production change. Record red first only when its assertion observes the intended missing behavior. Diagnose and correct setup or import errors before counting them as proof. A prior pass can reflect existing coverage, check that gap before adding more tests. Do not manufacture a red receipt. Use the [behavior proof](../local-qa/SKILL.md#3-the-break-it-pass) for changed obligations without a valid failing reproducer.
- Match the local idiom, not its defects. Follow the surrounding code's conventions, naming, file layout, import style, so a new file reads as part of the codebase. Where that code violates this plot's standard, the standard wins for the lines you write, do not replicate bad structure to blend in.
- Minimal diff. Do exactly what the step says. Every changed line traces to `## Scope`. When you notice adjacent work worth doing, name it in one line and do not do it.
- If a named test is clearly deferrable, say which and why.

When the plot requires `groom`, invoke it for the planned document list before Verify. Include documents affected by an approved fix, keep edits within the accepted scope and finish them before proof and review.

Before Verify, apply the global lean-design standard and run static dead-code checks locally where CI lacks them.

### 3. Verify

Two parts, both before handoff.

Checks first. Run every targeted check your change affects or the plan names, naming the ladder rung (`_system/guidelines/code-and-repos.md`) for each new check. The full suite and local gates run once in step 5. Never edit a passing test to hide a failure.

Then run the smallest path against one of the plan's acceptance criteria and show the actual user result. Green gates alone do not show that result. Keep valid nominal evidence for step 5. Repeat execution only for a distinct claim, changed input or unresolved failure. The adversarial pass remains step 5. If the intended result fails, fix it now.

### 4. Record

Append under `## Implementation`, the files changed with one line each, the tests added and what they cover, the gate results, the acceptance criterion you exercised with its observed output, and anything deferred with its one-line trade-off.

Then report the branch, files changed and gate results, with step 5 next because green tests are not proof. In the automatic post-plan path, retain this evidence in the task notes and continue directly to `local-qa` and `ripe`.

In scoped fix-pass mode, prove the edited lines with every affected suite and acceptance claim. Use the full suite when impact cannot be bounded. Apply the [behavior proof](../local-qa/SKILL.md#3-the-break-it-pass) to each distinct changed behavior or trust boundary, restore controls exactly and run `ripe`. Continue as `execute-plan` directs to final shipping and the operator handoff at step 8 only when everything passes and is proven, otherwise halt and report to the operator. The guide is written before the diff check, which runs it.

## Rules

- A read-only sweep's subagent call names the cheapest model by default ([swarm mode](../plot-session/swarm-mode.md#subagents-inside-a-session)).
- The plan is the spec. If you disagree with it, raise it, do not silently diverge.
- Read before you write. No exceptions.
- If a required edit touches a file within 5 percent of its applicable cap or above it, split the file or ask the operator. Never compress or delete unrelated text to make room.
- After changing a name, rule, value or behaviour, search the repository for its second copy. Update or report each hit, keeping the existing scope and halt rules.
- Tests are part of the work. If the plan forgot a test the change obviously needs, write it and say so.
- Fail loudly. If a gate fails, read the leading `FAIL` block first (failing target, file, line, assertion diff and regression-against-main status) before opening raw logs, and report it rather than making speculative changes.
- Do not commit. That is the deliver step.
