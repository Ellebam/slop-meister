---
name: test-guide
description: "Write runnable test scenarios for an observable change, including scripts and rendered instructions. Produce commands with expected results or product interactions for the operator or the step 6 diff check."
---

# Test guide

Write a runnable guide for the changed behavior using copyable commands with expected output or exact product interactions for the step 6 diff check (a fresh independent session from a clean checkout) or the operator.

Only a change with no observable behavior (prose typo, comment, rename with identical renders) gets a one-sentence N/A. Scripts, launchers and executed instructions have observable behavior. Missing access or environment is blocked, not N/A. Every diff-checked change needs at least one scenario.

Read the task notes, acceptance criteria, `## Validation`, changed files and `How the independent check reaches the change`.

## What the check gets

For multi-repository sessions, the primary is the check root and companions stay at `.slopmeister-repos/<name>`. Use relative paths and include a combined consumer scenario.

The check runs in a fresh copy of the snapshot commit or frozen candidate with no `.venv`, installed packages, notes, local state or worker scratch files, using documented setup commands. For a local service needing allocated ports, state that requirement and stop unless step 6 can reserve the slot (borrowing the worker's existing allocation exclusively per `execute-plan` and `docs/slots.md`, never copying `.slot.env` or starting a second slot). The checker can run shell commands and read files, has no skills, starts no agents and cannot reach a physical phone or screen. Create any needed scenario state inside the guide.

Include a runnable scenario for every acceptance check the independent tester can execute, including the plot's declared end-to-end environment when one exists, so the fresh session proves it before the push question. The checker also adds at least one input or flow of its own beyond the guide. For changes with a visible UI, include headless-browser phone (`390x844`) and desktop (`1440x900`) screenshot checks when a headless route exists (move them to `## Operator checks` when no headless route exists, and for `desktop`-skill app windows keep its no-copy rule and describe the viewed screenshot in text). Put checks reserved for the operator's device, account, approval or judgment under `## Operator checks` with action and expected result.

## Write

1. Give a short user-result summary and exact clean-checkout setup, boot or render commands with success checks. Own required dependencies or declare real host requirements.
2. Give each scenario a unique heading `### Scenario <id>: <title>` (lowercase letters, digits, underscores or hyphens), covering happy path, wrong-input/edge cases and non-mutating falsification cases from `## Validation` (keep subject mutations in the worker's break-it pass, and put disposable fixtures outside the checkout when needed). Give ordered actions, expected results and concrete failure signs. Setup or guide faults are `could_not_run`, not product failures.
3. Follow each acceptance check's `Proof route:` in `## Plan` (a missing route stays an operator or blocked check). Derive expected results from real files, output or contracts, never exact model text, token counts, timings or total test counts. Apply [behavior proof](../local-qa/SKILL.md#3-the-break-it-pass) and the subject-signal rule: verify exit status and subject activity before printing a nonempty marker for empty-output success, and include a positive control when capture could hide execution.
4. Record exact test-created paths and their bytes before the test, and remove only recorded files whose bytes still match what the test wrote, preserving changed or unrecorded files.
5. Save `<TASK-ID>-TEST-GUIDE.md` in the worktree's Git-ignored scratch directory (adding its exact path to Git `info/exclude` if needed, and Git-free sessions use their own scratch directory, never the harness scratchpad) and record its absolute path in the notes. Preserve scenario IDs on revision.

Step 6 runs this guide per `execute-plan`. Preserve exact scenario statuses and guide findings in the [task summary](../execute-plan/task-summary.md). Testing acceptance and harvest still require the operator's order or a valid Hypergrowth grant under its completion limits. Never rebase or rewrite the branch to produce the guide unless `How the independent check reaches the change` requires it.
