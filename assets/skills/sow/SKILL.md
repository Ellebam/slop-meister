---
description: "Plan spine steps 1 and 2 before edits. Ask once when a decision is needed."
effort: high
---

# Sow

Check `execute-plan` reuse for follow-ups. Only write `<workspace folder>-NOTES.md`, create a missing branch and make explicitly requested Bloom artifacts. No source changes.

## Read

1. The ticket with its linked issues and pull requests, from the project's tracker or the operator's prose. The live ticket is read-only. Before starting new implementation, search all branches and their history, pull request titles and bodies in every state, and worktree lists and contents for this ticket. A branch-name check is not enough. Prior or competing work stops new implementation until ownership and continuation are resolved through the existing decision route. The current already-ordered workspace alone is not competing work. Keep an existing operator decision to resume it.
2. The code the change lands on, what calls it and its history. Search semantic consumers as well as imports, including bare directory names in copy lists, fixtures and commands. For a shared replacement, name the existing capabilities and consumers it must preserve, and include their affected files in scope before approval. For a bug, find where actual diverges from expected. Also reproduce the reported failure with a read-only command against the real state it failed on, not only a scratch copy, and plan that same command as an acceptance check of the fix. If that needs a live-environment probe or another action reserved for operator intent, do not run it, request it in the one message and write `not reproduced live` in the plan. For a feature or operational task, trace the existing path to the requested result before proposing a new integration, credential or service. Find the extension point and the pattern next to it. When the change touches CI, build, packaging, release or test-harness behavior, check the files and actions that wire it in, including CI workflows, ignore files, shared fixtures, release scripts and slot-service actions. List affected files in `## Scope` up front and needed slot-service actions in `## Plan`, or name each as out of scope with the reason. Do not audit the repository, anything outside the change gets one line.
3. Read the plot’s context and binding designs. Identify uncovered surfaces as gaps.

When the plot requires `groom`, use its read-only discovery to name affected repository documents and vault notes. Include their paths in `## Scope`. Under `## Plan`, list each document with one action, update, cut, merge or move. If none is affected, write `none` with a one-line reason.

## Design

Trace the visible outcome through each layer and repository, marking working and missing parts. Start with the smallest deliverable on the real path. Give its acceptance command and expected result. Run it before widening. Harness setup and dry runs cannot prove it. For CI-only results the tracer is PR CI. Name required authority and access. Avoid speculative layers and edge cases.

Do not split a task on your own or impose a fixed size limit. If a ticket looks large and the operator has not already decided, ask briefly in the opening `Your call` whether to run it as one task or split it into smaller testable gates and pull requests, noting separate file slices where helpful.

Separate the ticket's required outcome from any mechanism it names, its proposed fixes are suggestions. A fork is real only when its options lead to different behaviour, visible output or scope and the ticket does not decide it. An operator decision, as the global rules define it, is always a fork. State every behaviour choice the ticket leaves open as a fork with its options, never as a remark inside another part. Security work is threat-mapped, name the concrete threat, the reachable path and the smallest sufficient change.

Choose proof depth from what the change touches and state it in the opening. Every change the step 6 diff check covers is also tested by it against the test guide, so the opening names no tester choice. Use existing tests for a covered code path, one real session per tool for instruction text when needed, a deploy window for a live system, and the must-fix gates for security. The operator can correct the proof with the plan answer. Extra probe or rerun rounds beyond that proof need the operator's order. Keep mandatory security, authority and recovery gates.

## Write the notes

```markdown
# <Task Title>

**Goal:** <one sentence> **Branch:** `<name>`

## Scope
<each repository and the file globs the implementation may touch there>

## Plan
<the end-to-end user path with existing and missing parts, step 1's runnable tracer bullet and acceptance command, later steps that widen it, affected files, regression tests, document actions and concrete risks>
<each acceptance check> Proof route: <the command, driven app or live read that proves it, or "missing <what>, recommend <one way to close it>">
Live check: <the exact command or action, the real system it runs against and the result that proves it, or "owed: <exact command>" when only a merge, install or deploy can run it, or "none: <why no live check is possible>">
```

For a Goal block (`docs/contracts.md`), copy the goal and treat each Done when item as an acceptance check.

Give each acceptance check a `Proof route:` that runs the change or reads the named live system. For gaps name the missing proof and a way to get it. Managed workers mail these to their manager at plan time with the opening if sent, then continue.

End `## Plan` with one `Live check:` driving the real user path, separate from tests. `execute-plan` runs it last. Point checks needing merge, install or deploy there.

{{TOOL:codex}}
Before the opening, call the native `create_goal` tool (Codex only, when available) with the Goal block as its objective, so the session keeps working toward it.
{{/TOOL}}

`## Scope` and `## Plan` are frozen headings. Tests under a listed area are in scope. Every code claim carries a file and line. A project gate that needs registration, a lint budget, a baseline file, an allowlist, gets its own step.

Select permanent tests by the shared [test-purpose rule](../implement/SKILL.md#test-purpose). Name the caller or input, observable consequence, coverage gap and ladder rung (`_system/guidelines/code-and-repos.md`) for each new check in the plan. Name each paid live check, its exact command and cost in sessions, plus access or operator-only install prerequisites before work starts. For an attended check, name the action only the operator can take, who needs to be available, what work can proceed meanwhile and the first step that needs their result. Arrange that action in the opening plan question. Use the existing authorized sign-in route for checks the worker can perform. Keep its secret and account approvals.

Run `slop workspace repository status --workspace <primary-worktree>`. Name every touched repository in `## Scope`. A missing repository follows the same operator question as a file outside scope. After the operator agrees, use the plot-session add command and read the member's agreement before editing. Keep the session's plot and approval rules. A different plot or policy is a scope halt, not a reason to design a permission system for ordinary work.

## Send the one message

Check the pin with `slop spine explain`. With `plan_required: false`, skip routine plan approval. Record the skip, never as consent. For true or unknown require a plan answer. Under [Hypergrowth](../plot-session/hypergrowth.md) you or your manager may answer routine questions. Record the decision, actual author and exact grant.

Always ask the operator about real forks, including splits, and obtain required consent. For every question use everyday words. Say what failed, if anything, why work stopped and what each option does. Explain tool errors. Recommend one option per question and give tradeoffs for each option.

Run `prune` on your draft plan. Follow [task summary](../execute-plan/task-summary.md), check the exact opening reply and send that checked text unchanged. In Details, give the first acceptance command, its expected result and the notes path.

When no answer is owed, send the opening and proceed to review. Otherwise use [board](../board/SKILL.md) first, one question per fork. Give numbers and link in Details. Wait for answers before review or edits. Managed workers mail the opening to their manager to post and relay verbatim, citing this rule for splits even under Hypergrowth. Without a board, use one [Bloom decision page](../bloom/SKILL.md#decision-pages) by standing request for three or more decisions. Link it in Details with one line per decision.

## Review the plan

Fold any feedback into `## Plan` once. Run `cross-tool-review` in plan mode for every new plan, then continue with `execute-plan`. For a follow-up, first check the reuse rule in `execute-plan`.
