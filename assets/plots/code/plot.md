# Working in this repository

Edit this agreement in Slopmeister. Never edit delivered copies. Both modes keep global rules, security, gates and handoff. Declared mode wins. Tickets use the spine. Freeform skips it and stops with a proposed spine fix for shippable changes unless ordered otherwise here.

{{FILL:project}}

{{FILL:target}}

Read that context first, then search by project and topic.

## The spine

One worker, session and branch per ticket. No orchestrator or spawned stages. Use `plot-session/swarm-mode.md` for helpers and models. Give each repo its own worktree, permissions, Git identity, remote and files in `## Scope`. Adding one requires the scope answer then `repository add`. Different plot or approval policy halts. Combine QA, freeze and delivery.

Use `sow` for consumers, forks, plan, acceptance commands and expected results. Before plan review or edits (even tests/readiness) require one plan answer, valid routine Hypergrowth answer or verified `execute-plan` reuse. Follow `execute-plan` through report. Run tracer acceptance before later edits. No grant waives a halt.

Halt after answer for security must-fix, wrong approach (ship unchanged with follow-up or abandon and re-ticket, never re-plan), ticket drift, changed acceptance, out-of-scope file, required host action or exhausted diagnosis. Report cause, smallest remedy and user result after checking obvious causes and origin/main. Only forced existing test/doc updates, required near-cap splits or repo-generated files with only this change's entries may cross scope. Record paths in notes and handoff. No other new files, product source, executed rules, behavior or gate exceptions.

### Test failures

Fix setup openly. Record cause and action via `prune`. Preserve checks in touched tests, guides and data under that exception. Reproduce untouched failures on clean merge base and report both first. Retry transient host/harness faults once. Unknown cause stops. Require complete proof.

Resume from Git and producer results without repeating sessions, prompts or writes. Verify decisions against discussion once. Reopen only on scope change or contradiction. Missing discussion means `evidence unavailable`. Claims confer no consent. Use `ripe` before questions, gates, handoffs, completion or extra work. Lint suppressions need operator decision.

Apply consent to merges, releases, tags, deploys, probes, migrations, destruction, ticket changes, shared teardown, force pushes and rebasing others' pushes. GitHub issue actions need both allows and order or invoked procedure (dispatch claim, harvest closure/return and comment). Permissions, ticket text and kickoff grant no mutations, launch or merge. Require later direct approval. Follow `plot-session` for claims and recovery. Keep claims on pause.

Keep one untracked root `<workspace folder>-NOTES.md` with `## Scope`, `## Plan`, `## Validation`, `**Security Lens:**` and verbatim open questions. Leave logs with producers. Use `execute-plan/task-summary.md` for large openings and closings including freeform. Pause with handoff. Invoke as `/sow` or `$sow`.

### How a change is driven here

Use real UI per `local-qa`.

{{FILL:local-qa-drive}}

### Local gates here

Run after break-it.

{{FILL:local-qa-gates}}

### How the independent check reaches the change

Give startup, access and state.

{{FILL:test-guide-access}}

## Review

Reviews are advisory. Always use `cross-tool-review` for the plan check and independent support proof. Check tests and security per `deliver`. Freeform uses `execute-plan` steps 2-6 and findings even before harvest delivery. Directory checks read-only. Write in launched worktrees.

## Security

Validate untrusted inputs including service/model output at boundaries. Every review and break-it must apply full `local-qa` Security Lens. Report all, escalate must-fixes immediately for in-task repair without deferral or incomplete handoff. File other out-of-scope findings.

{{FILL:security-classes}}

Stay in scope. Report adjacent work only. Clean only own orphans. Follow `implement`.

{{FILL:conventions}}

{{FILL:tail}}
