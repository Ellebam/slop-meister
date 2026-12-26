---
name: local-qa
description: "Prove behavior, challenge it and run local gates before delivery."
---

# Does it work?

Step 5 of the spine. Green tests are necessary and not sufficient. Prove your solution in the real implementation first, with the real entry point and at least one wrong input, aiming for Support and the Reviewer to find nothing.

Before starting, read `How a change is driven here` and `Local gates here` in this repository's working agreement. Empty sections keep the generic rule below.

## Process

### 1. Run the acceptance commands

For a multi-repository session, check the saved members against `## Scope` and exercise the combined user path across them. Reuse valid current-revision evidence when subject and inputs are unchanged. Repeat execution only for a distinct claim, changed input or resolved failure. Cite each planned test by file and line, or report it missing. Diagnose and fix a non-runnable acceptance command within scope.

Run each acceptance check (Done when entries included) by its `Proof route:` in `## Plan`. A check that bypasses the changed code, copies plan or guide output, or tests an unchanged path is Weak, never PASS. A missing route stays missing until closed. Run the plan's `Live check:` and entries routed to it at the end of `execute-plan`, not here.

Before marking a check Weak or calling a failure a test limit, ask whether a key, seed, service or setting is missing from the task environment. That is an environment defect, never a Weak proof or test limit for the operator. Mail your managing bot once via [communicate.md](../launch-agent/communicate.md#exchange-and-check) (`ikarus mail send --wait-ms 0`, subject `Environment gap: <item>`, keys `gap`, `check`, `error`, `fix` and `notes`, keeping secrets out), record the gap in task notes so you never repeat it, and continue work that does not need the missing value without stopping the task (an unmanaged worker reports the gap in its result, never as a test limit).

Require an observed subject signal before claiming absence. Use a positive control when setup, capture or fallback could pass without running the subject, assert the intended stage and diagnostic for negative cases, and check the actual result behind any fallback status code. Do not claim portability from local success alone: run in a minimal environment or own fixture dependencies, and report unproven platforms. Run probe, backup and restore loops from a reviewed scratch file, never inline.

### 2. Drive the change as its user

Unconditional. Reach the change through its real user interface: a screen through that screen, a script by running it, an endpoint by calling it, a config by loading it through its consumer. Confirm built, bundled or rendered outputs contain your edit. When the planet or its field context note declares an end-to-end environment, prove the change there, since unit-level and author-run checks alone are not enough.

Use the field context note's default local and live test routes and respect their stated limits (name the gap instead of trying an unreachable route). Routes are defaults: choose a better proof when the change needs it and say why. When a written route works, move its last-worked date at docking with `recalibrate`. When a route fails or a better route is found, update the field note's test route directly under the global vault status and commit rules and note the edit in your report.

1. Seed the cohort state that makes the change observable, not only the pre-existing happy path.
2. Exercise a partial choice and at least one wrong input, not only all-on and all-off.
3. Continue past the expected outcome to a normal user state. An unactionable error or repeating failure is a finding.

A repo-created second factor for a seeded test account against a loopback-only local auth server is fixture data, not account MFA: mint and enter codes inside one local process without printing them, scoped to that task environment and account.

For changes with a visible UI, capture and verify phone (`390x844`) and desktop (`1440x900`) screenshots in the worktree's Git-ignored scratch directory (or add its exact path to Git `info/exclude`, and Git-free sessions use their own scratch directory, never the harness scratchpad). Publish a test page or screenshot page for the operator through Holodeck with the [Hologram](../hologram/SKILL.md) publisher, so it opens on the phone. Put a decision's evidence screenshots on its board question with `post --image` ([board formats](../board/formats.md#images)). Use a Mac Tailscale Serve link only after Holodeck failed, and say that no Holodeck link was verified. A live app server keeps its own route. For a Mac app window driven via the `desktop` skill, its no-copy rule wins: describe the viewed screenshot in text instead of saving it. For a design-referenced layout, compare each changed section and every expanded, collapsed and empty state against its matching reference crop and list remaining differences. For factual claims, verify every claim against its authoritative source (a missing or inaccessible source blocks proof).

### 3. The break-it pass

Every review and break-it pass emits one `**Security Lens:**` line with file, line and severity, or a verified-clean declaration naming actual checks and evidence. Cover secrets and sensitive-data handling, untrusted inputs including service and model output, trust-boundary validation, authentication, authorization and privilege boundaries, injection, unsafe evaluation and command execution, output encoding, logging and data exposure, filesystem and path safety including traversal and temporary-file permissions, process isolation and lifecycle safety, resource exhaustion, blocking and denial-of-service risks, dependency and supply-chain integrity, and safe execution of target code during review or testing. Keep sensitive logs redacted. For security must-fixes use [tests and security](../deliver/SKILL.md#2-tests-and-security).

Three arms.

1. Behavior proof. For each distinct changed behavior or trust boundary without a failing reproducer, apply a meaningful subject mutation or control and confirm the relevant check fails (a wording deletion alone proves no reachable failure). For mutations, isolate compiled caches in a fresh directory shared by all child processes of that run. Restore temporary edits from copies and verify checksums of every touched file. Retain a control only under [Test purpose](../implement/SKILL.md#test-purpose).
2. Adversarial falsification. For each "verified clean" claim, try one concrete counterexample from real usage and fix any that holds.
3. Security Lens. Emit one `**Security Lens:**` line over the diff per the working agreement's security section, naming findings or verified-clean checks. Fix any must-fix class now.

### 4. The local gates

Read the repository's CI configuration and list the jobs and commands selected by the changed paths. Run every locally runnable job within the gate rule below, reusing matching evidence and leaving CI-only jobs named under Weak with their reason.

With [routine steps](../merge/SKILL.md#routine-steps) on, run here only the quick static checks and the focused tests. The one full gate is then `ikarus spine gate` on the final version in `execute-plan`, and it replaces every local run of the same tests. Otherwise run each gate named in `Local gates here`, except `ikarus spine gate`, once after the break-it pass. Run a gate again only when it failed or a later fix has unbounded impact. Other fixes run affected checks. When a check fails, read the leading `FAIL` summary (file, line, diff and regression marker) before opening raw logs. Apply `offload` and Test failures to failed checks, and tear down only what you started.

### 5. Prove and record

Run `probe` against the task and its acceptance. Write `## Validation` in the notes with the date, each acceptance check (PASS, FAIL or Weak, route and output), what you drove and saw, the three break-it arms with `**Security Lens:**`, and local gate results. List every Weak proof and missing route under the handoff's Weak line with one recommendation to close it, never a missing key, seed, service or setting (which goes to your managing bot as an environment gap). A managed worker merges only after its manager relays the answer and reviews the done result, also under Autopilot, unless [routine steps](../merge/SKILL.md#routine-steps) cover the merge. Continue per `execute-plan`.

## Rules

- Subagents follow [swarm mode](../launch-agent/swarm-mode.md#subagents-inside-a-session).
- No remote mutation here. Shipping belongs to `execute-plan`.
- Edits here fix only concrete findings from this step. Apply `offload` to extras and stop if the plan's approach must change.
