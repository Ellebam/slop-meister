---
description: "Sow: read the ticket and the code, set the scope, draft the plan and send the operator one message. Spine steps 1 and 2, before any source change."
effort: high
---

# Sow

Steps 1 and 2 of the spine. For a follow-up, check the reuse rule in `execute-plan` before asking for another plan answer. Writes only to `<workspace folder>-NOTES.md` and creates the branch if none exists, except Bloom artifacts under the operator's explicit request. No source changes.

## Read

1. The ticket with its linked issues and pull requests, from the project's tracker or the operator's prose. The live ticket is read-only. Before starting new implementation, search all branches and their history, pull request titles and bodies in every state, and worktree lists and contents for this ticket. A branch-name check is not enough. Prior or competing work stops new implementation until ownership and continuation are resolved through the existing decision route. The current already-ordered workspace alone is not competing work. Keep an existing operator decision to resume it.
2. The code the change lands on, what calls it and its history. Search semantic consumers as well as imports, including bare directory names in copy lists, fixtures and commands. For a shared replacement, name the existing capabilities and consumers it must preserve, and include their affected files in scope before approval. For a bug, find where actual diverges from expected. Also reproduce the reported failure with a read-only command against the real state it failed on, not only a scratch copy, and plan that same command as an acceptance check of the fix. If that needs a live-environment probe or another action reserved for operator intent, do not run it, request it in the one message and write `not reproduced live` in the plan. For a feature or operational task, trace the existing path to the requested result before proposing a new integration, credential or service. Find the extension point and the pattern next to it. When the change touches CI, build, packaging, release or test-harness behavior, check the files and actions that wire it in, including CI workflows, ignore files, shared fixtures, release scripts and slot-service actions. List affected files in `## Scope` up front and needed slot-service actions in `## Plan`, or name each as out of scope with the reason. Do not audit the repository, anything outside the change gets one line.
3. The context documents this plot names for the area, and any binding design artifacts for a surface you change. If none covers the surface, say the work is a gap-fill.

When the plot requires `groom`, use its read-only discovery to name affected repository documents and vault notes. Include their paths in `## Scope`. Under `## Plan`, list each document with one action, update, cut, merge or move. If none is affected, write `none` with a one-line reason.

## Design

For every spine, including a single repository, trace the user result from its entry point through each layer and repository to the visible outcome. Mark what already works and what is missing. Make step 1 a tracer bullet that carries the smallest deliverable through its real path, with its own acceptance command and visible expected result. Run the deliverable itself. A working test harness is setup, not the tracer. When the user result exists only in continuous integration (CI), the pull request CI run is the tracer. Name the authority and access that run needs. Do not substitute a local harness or dry run. Later steps widen the working path. Do not invent layers or plan speculative edge cases before that first feedback.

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

When the kickoff carries a Goal block, as `docs/contracts.md` describes it, its `Goal:` line is the notes' goal and each of its Done when entries is an acceptance check of the plan.

Under `## Plan`, give every acceptance check, Done when entries included, one `Proof route:` line. A route runs the changed code or reads the live system the check names. When you cannot reach such a route, write what is missing and one recommended way to close the gap, such as a fixture, a test account, a simulator, a staging read or a read action. A managed worker mails each missing route with its recommendation to its manager at plan time, in the one message when it sends one, and keeps working.

End `## Plan` with one `Live check:` line, which `execute-plan` runs as the last step of the spine. It drives the change where it lives, the way its user meets it, not a test suite. A Done when entry that only a merge, install or deploy can prove names this line as its proof route.

{{TOOL:codex}}
Before the opening, call the native `create_goal` tool (Codex only, when available) with the Goal block as its objective, so the session keeps working toward it.
{{/TOOL}}

`## Scope` and `## Plan` are frozen headings. Tests under a listed area are in scope. Every code claim carries a file and line. A project gate that needs registration, a lint budget, a baseline file, an allowlist, gets its own step.

Select permanent tests by the shared [test-purpose rule](../implement/SKILL.md#test-purpose). Name the caller or input, observable consequence, coverage gap and ladder rung (`_system/guidelines/code-and-repos.md`) for each new check in the plan. Name each paid live check, its exact command and cost in sessions, plus access or operator-only install prerequisites before work starts. For an attended check, name the action only the operator can take, who needs to be available, what work can proceed meanwhile and the first step that needs their result. Arrange that action in the opening plan question. Use the existing authorized sign-in route for checks the worker can perform. Keep its secret and account approvals.

Read the session's repository list through `repository status` in the invoking Slopmeister. Name every touched repository in `## Scope`. A missing repository follows the same operator question as a file outside scope. After the operator agrees, use the plot-session add command and read the member's agreement before editing. Keep the session's plot and approval rules. A different plot or policy is a scope halt, not a reason to design a permission system for ordinary work.

## Send the one message

Run `prune` on your draft plan. Follow [task summary](../execute-plan/task-summary.md), check the exact opening reply and send that checked text unchanged. In Details, give the first acceptance command, its expected result and the notes path.

Where the decision board is set up, post the one message's question on the [board](../board/SKILL.md) first, with each fork as its own question when several are open, and name each number and the board link in Details. A managed worker mails the message to its manager for posting. In that mail, flag any split choice as an operator decision even under Hypergrowth, cite this rule and ask the manager to post both options and relay the answer verbatim. Elsewhere, when three or more operator decisions are open, use one [Bloom decision page](../bloom/SKILL.md#decision-pages) by standing request and link it in Details with one line per decision. The chat message still carries every recommendation with pros and cons per option. This is still the one plan question, and source edits still wait for the answer.

Only the operator decides whether to split a task, even under Hypergrowth. Under a valid grant of [Hypergrowth](../plot-session/SKILL.md#hypergrowth), you or your own manager may decide the routine plan answer. Record the choice, its actual decision maker and the exact grant in task notes, then continue to plan review. Do not label it as the operator's answer. Otherwise stop until the operator answers. This is the spine's one plan question.

## After the answer

Fold the operator's feedback into `## Plan` in place, without a second question. Run `cross-tool-review` in plan mode for every new plan, then continue with `execute-plan`. For a follow-up, first check the reuse rule in `execute-plan`.
