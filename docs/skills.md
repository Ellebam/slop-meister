# Skills

Every launched session receives the same shared skills, rendered from [`src/skills/`](../src/skills/). Claude Code invokes a skill as `/sow`, Codex invokes it as `$sow`, and Antigravity (`agy`) reads the Codex `.agents/skills/` rendering too.

[Overview](../README.md) · [All documentation](README.md) · [One session, start to finish](session-walkthrough.md)

- **Agent:** the session runs the skill automatically at the right point.
- **Agent, on your word:** the session runs it only when you ask.
- **Operator:** only you start it, in plain words or by invoking the skill directly.

| Skill | What it does | When | Who |
|---|---|---|---|
| [sow](../src/skills/sow/SKILL.md) | Reads the ticket and code, sets the scope, drafts a plan, and sends one clear proposal. | Spine steps 1 and 2 | Agent |
| [cross-tool-review](../src/skills/cross-tool-review/SKILL.md) | Has another tool (Claude Code, Codex, or `agy`) review the plan or diff once, then verifies, prunes, and applies surviving findings. | Spine steps 3 and 6, and before a freeform push | Agent |
| [execute-plan](../src/skills/execute-plan/SKILL.md) | Drives an approved plan through implementation, local QA, diff review, fix pass, and `deliver`. | After plan review | Agent |
| [implement](../src/skills/implement/SKILL.md) | Builds the plan test-first (starting with the tracer bullet), or applies surviving review fixes. | Spine steps 4 and 7 | Agent |
| [local-qa](../src/skills/local-qa/SKILL.md) | Runs acceptance checks, drives the change as its user, tries to break it, and runs local gates. | Spine step 5 | Agent |
| [ripe](../src/skills/ripe/SKILL.md) | Checks whether the work delivers the intended outcome, flags overwork, and runs the context check before ending each worker turn. | Before any question, handoff, or done claim | Agent |
| [groom](../src/skills/groom/SKILL.md) | Keeps affected repository docs and vault knowledge accurate, short, and in one place. | Before review when required, at harvest, or on request | Agent or operator |
| [prune](../src/skills/prune/SKILL.md) | Reassesses findings, plans, diffs, or drafts to drop false alarms and needless complexity. | After a review, or whenever asked | Agent or operator |
| [rinse](../src/skills/rinse/SKILL.md) | Audits outward text (commits, PRs, reviews, Jira, Confluence, published pages, messages) for plain wording, project voice, private-repo links, and workflow traces. Read-only. | Before any outward text leaves, and after every edit | Agent or operator |
| [council](../src/skills/council/SKILL.md) | Has the default model of Claude Code, Codex, and `agy` grade one named subject from 1 to 10 in one table with reasons, read-only. | When you ask for a council or multi-model rating | Agent, on your word |
| [ci-rerun](../src/skills/ci-rerun/SKILL.md) | Retries initially failed CI jobs once for the saved task branch or its exact merge, reports results, and logs flaky tests. | Suspected transient CI failure | Agent |
| [deliver](../src/skills/deliver/SKILL.md) | Commits, pushes the task branch, and opens or updates the pull request. Idempotent. | After diff review and fix pass, and inside harvest | Agent |
| [test-guide](../src/skills/test-guide/SKILL.md) | Writes runnable scenarios with expected results for the step-6 diff check and your own testing. | After local QA, before diff review | Agent |
| [harvest](../src/skills/harvest/SKILL.md) | Ends the session cleanly in any plot: grooms docs/vault, merges or hands back as ordered, closes tickets, reports, and removes the worktree. | Spine step 10, or whenever you order the end | Operator |
| [merge](../src/skills/merge/SKILL.md) | Merges the PR after green checks and updates local `main`. | Inside harvest | Operator |
| [plot-session](../src/skills/plot-session/SKILL.md) | Launches a worker for a plot with fixed configuration and kickoff, confirms delivery, and handles recovery. | Ordered dispatch or verified automatic context recovery | Agent, on your word for fresh dispatch |
| [slot](../src/skills/slot/SKILL.md) | Allocates an isolated worktree with its own ports and Docker resources, then launches a worker into it. | Tasks that run a project stack beside other work | Agent, on your word |
| [dummy](../src/skills/dummy/SKILL.md) | Explains one decision plainly with options, pros and cons, and a recommendation. | When a topic is not landing | Agent or operator |
| [bloom](../src/skills/bloom/SKILL.md) | Generates a browser-checked HTML visual explainer, published via [Grove](agent-hosts.md#grove) where configured. | On request, or for 3+ open decisions without a board | Agent or operator |
| [board](../src/skills/board/SKILL.md) | Posts an operator question on the optional [decision board](board.md), picks up answers by number, and withdraws superseded questions. | Every operator question where a board is set up | Agent |
| [browser-login](../src/skills/browser-login/SKILL.md) | Signs into an authorized HTTPS service inside a dedicated agent Chrome profile under secret-tier checks. | When you ask a worker to sign into a website | Agent, on your word |
| [desktop](../src/skills/desktop/SKILL.md) | Takes a screenshot of the task's app window on macOS and clicks or types via Orca computer use, keeping screenshots out of notes and Git. | Tasks needing GUI control no CLI, API, or browser reaches | Agent |
| [glean](../src/skills/glean/SKILL.md) | Compares two complete weeks of sessions and writes a verified recap in your private vault. | On request or on the [optional macOS schedule](home-install.md#optional-weekly-sessions) | Agent, on your word |
| [workstation](../src/skills/workstation/SKILL.md) | Sets up macOS or Ubuntu, diagnoses failed launches or tools, and updates installed tools. | When you say "onboard me", or when something breaks | Agent or operator |
| [Whole-vault audit with groom](../src/skills/groom/SKILL.md) | Audits a vault scope for broken links, orphans, and drift, and applies approved cleanup. | When you ask | Agent, on your word |
| [vault-todos](../src/skills/vault-todos/SKILL.md) | Rolls, cleans up, and adds tasks in your vault's To-Do files. | When you ask | Agent, on your word |

A plot can also ship its own skills under `plots/<plot>/skills/` (for example [`example-check`](../plots/example-app/skills/example-check/SKILL.md)). See [Plot procedure trees](plot-shape.md#plot-procedure-trees) for how plot skills extend or override shared skills.
