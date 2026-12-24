# Skills

A skill is a written procedure that an agent follows for one job. Every launched agent gets the same shared skills, rendered from [`assets/skills/`](../assets/skills/) for the tool it runs in. Ikarus supports Claude Code, Codex, agy and OpenCode. You can call a skill as `/flight-plan`, or `$flight-plan` in Codex. Most skills start by themselves at the right point of the work.

[Overview](../README.md) · [All documentation](README.md) · [One session, start to finish](session-walkthrough.md)

## Where to start

These skills cover four ways to use Ikarus.

- Run many agents at once. `launch-agent` starts an agent per task in its own worktree. `slot` gives a worktree its own ports and Docker resources, so you run and test projects side by side.
- Grow project memory. `dock` and `recalibrate` update project notes when a task closes so the next agent starts with them. `starlog` compares two complete weeks of sessions and proposes one improvement.
- Let bots manage work. A bot uses `launch-agent` to start agents, watch them and check finished work against the goal.
- Let agents work alone and fast. `flight-plan`, `execute-plan` and `local-qa` carry a task from plan to tested pull request. `board` collects the decisions that need you.

## All skills

- **Agent:** the session runs the skill automatically at the right point.
- **Agent, on your word:** the session runs it only when you ask.
- **Operator:** only you start it, in plain words or by invoking the skill directly.

| Skill | What it does | When | Who |
|---|---|---|---|
| [flight-plan](../assets/skills/flight-plan/SKILL.md) | Reads the ticket and code, sets the scope, drafts a plan, and sends one clear proposal. | Spine steps 1 and 2 | Agent |
| [cross-tool-review](../assets/skills/cross-tool-review/SKILL.md) | Has a second model of your choice check the plan and independently test the change. | Spine steps 3 and 6 | Agent |
| [execute-plan](../assets/skills/execute-plan/SKILL.md) | Drives an approved plan through implementation, local QA, fixes, and `deliver`. | After plan approval | Agent |
| [implement](../assets/skills/implement/SKILL.md) | Builds the plan test-first (starting with the tracer bullet), or applies surviving review fixes. | Spine steps 4 and 7 | Agent |
| [local-qa](../assets/skills/local-qa/SKILL.md) | Runs acceptance checks, drives the change as its user, tries to break it, and runs local gates. | Spine step 5 | Agent |
| [probe](../assets/skills/probe/SKILL.md) | Checks whether the work delivers the intended outcome and flags overwork. | Before any question, handoff, or done claim | Agent |
| [recalibrate](../assets/skills/recalibrate/SKILL.md) | Keeps affected repository docs and vault knowledge accurate, short, and in one place. | Before review when required, at docking, or on request | Agent or operator |
| [offload](../assets/skills/offload/SKILL.md) | Reassesses findings, plans, diffs, or drafts to drop false alarms and needless complexity. | After a review, or whenever asked | Agent or operator |
| [filter](../assets/skills/filter/SKILL.md) | Audits outward text (commits, PRs, reviews, Jira, Confluence, published pages, messages) for plain wording, project voice, private-repo links, and workflow traces. Read-only. | Before any outward text leaves, and after every edit | Agent or operator |
| [council](../assets/skills/council/SKILL.md) | Has three models from different makers grade one named subject from 1 to 10 in one table with reasons, read-only. | When you ask for a council or multi-model rating | Agent, on your word |
| [ci-rerun](../assets/skills/ci-rerun/SKILL.md) | Retries initially failed CI jobs once for the saved task branch or its exact merge, reports results, and logs flaky tests. | Suspected transient CI failure | Agent |
| [deliver](../assets/skills/deliver/SKILL.md) | Commits, pushes the task branch, and opens or updates the pull request. Idempotent. | After proof and inside docking | Agent |
| [test-guide](../assets/skills/test-guide/SKILL.md) | Writes runnable scenarios with expected results for independent testing. | After local QA | Agent |
| [dock](../assets/skills/dock/SKILL.md) | Ends the session cleanly in any planet: updates docs and vault, merges or hands back as ordered, closes tickets, reports, and removes the worktree. | Spine step 10, or whenever you order the end | Operator |
| [merge](../assets/skills/merge/SKILL.md) | Merges the PR after green checks and updates local `main`. | Inside docking | Operator |
| [launch-agent](../assets/skills/launch-agent/SKILL.md) | Launches a worker for a planet with fixed configuration and kickoff, confirms delivery, and handles recovery. | Ordered dispatch or verified automatic context recovery | Agent, on your word for fresh dispatch |
| [slot](../assets/skills/slot/SKILL.md) | Allocates an isolated worktree with its own ports and Docker resources, then launches a worker into it. | Tasks that run a project stack beside other work | Agent, on your word |
| [dummy](../assets/skills/dummy/SKILL.md) | Explains one decision plainly with options, pros and cons, and a recommendation. | When a topic is not landing | Agent or operator |
| [hologram](../assets/skills/hologram/SKILL.md) | Generates a browser-checked HTML visual explainer, published via [Grove](agent-hosts.md#grove) where configured. | On request, or for 3+ open decisions without a board | Agent or operator |
| [board](../assets/skills/board/SKILL.md) | Posts an operator question on the optional [decision board](board.md), picks up answers by number, and withdraws superseded questions. | Every operator question where a board is set up | Agent |
| [browser-login](../assets/skills/browser-login/SKILL.md) | Signs into an authorized HTTPS service inside a dedicated agent Chrome profile under secret-tier checks. | When you ask a worker to sign into a website | Agent, on your word |
| [desktop](../assets/skills/desktop/SKILL.md) | Takes a screenshot of the task's app window on macOS and clicks or types via Orca computer use, keeping screenshots out of notes and Git. | Tasks needing GUI control no CLI, API, or browser reaches | Agent |
| [starlog](../assets/skills/starlog/SKILL.md) | Compares two complete weeks of sessions and writes a verified recap in your private vault. | On request or on the [optional macOS schedule](home-install.md#optional-weekly-sessions) | Agent, on your word |
| [workstation](../assets/skills/workstation/SKILL.md) | Sets up macOS or Ubuntu, diagnoses failed launches or tools, and updates installed tools. | When you say "onboard me", or when something breaks | Agent or operator |
| [Whole-vault audit with recalibrate](../assets/skills/recalibrate/SKILL.md) | Audits a vault scope for broken links, orphans, and drift, and applies approved cleanup. | When you ask | Agent, on your word |
| [vault-todos](../assets/skills/vault-todos/SKILL.md) | Rolls, cleans up, and adds tasks in your vault's To-Do files. | When you ask | Agent, on your word |

A planet can also ship its own skills under `plots/<plot>/skills/` (for example [`example-check`](../assets/plots/example-app/skills/example-check/SKILL.md)). See [Planet procedure trees](plot-shape.md#planet-procedure-trees) for how planet skills extend or override shared skills.

## Choose the models

The skills work with the builder, checker and final reviewer roles. You set the tool and model of each role per task with an option, or for all tasks in `~/.config/slop/spine.toml`. You can change them any time for the next task.

```toml
[profile.default.support]
tool = "agy"
```

Here `support` is the checker. `ikarus spine resolve` shows the result.

## Old and new names

Nine skills have new names. The old names stay valid for good.

| New name | Old name |
| --- | --- |
| `flight-plan` | `sow` |
| `launch-agent` | `plot-session` |
| `dock` | `harvest` |
| `probe` | `ripe` |
| `starlog` | `glean` |
| `recalibrate` | `groom` |
| `filter` | `rinse` |
| `offload` | `prune` |
| `hologram` | `bloom` |

In Claude Code, `/dock` and `/harvest` open the same skill. In Codex, `$dock` and `$harvest` do. The word alone in an ordinary sentence starts nothing.

Three more words changed. An order that opens a hard limit starts with `override:` or, as before, with `plow:`. A planet is what was called a plot. Autopilot is what was called Hypergrowth. Files, folders, settings and commands keep `plot`. In `plot.toml`, `[hypergrowth]` still works, and `[autopilot]` is the new setting. A file with both is refused.

A private skill in `skills/harvest/` still replaces the shared one. A private folder under both names is refused. A bot list takes both names. Update every computer first. Then use the new words in a bot list or `plot.toml`. An older program refuses them.

Run `node fixtures/skills/pick.mjs <model>` to check that the names lead models to the right skill. Each round is one paid answer.
