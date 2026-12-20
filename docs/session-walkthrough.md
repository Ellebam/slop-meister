# One session, start to finish

Suppose a shop lists four products, and you want a search box that filters the list as you type. This walkthrough follows that task from your first message to an Orca bot through independent testing and your merge decision.

[Overview](../README.md) · [All documentation](README.md) · [Skills](skills.md)

## Contents

- [Start a task](#start-a-task)
- [What the worker receives](#what-the-worker-receives)
- [The ten steps (the spine)](#the-ten-steps-the-spine)
- [Pause and resume](#pause-and-resume)
- [What remains afterwards](#what-remains-afterwards)
- [Follow-up work on a task branch](#follow-up-work-on-a-task-branch)

## Start a task

On a new macOS or Ubuntu machine, finish [Get started](../README.md#get-started) first so your workstation and [Orca bots](orca.md#bots) are ready.

Open your project's manager bot in Orca (for example `bot:Lead`, adapted from [`assets/home/orca/bots/lead.md`](../assets/home/orca/bots/lead.md)) and ask what work is open. Then tell the bot which issue to start and which tool should build it:

> "Launch the search-box issue with Claude." (Or pick Codex, or `agy` if the plot enables `target.unattended = true`.)

The bot reads the issue, writes a short **kickoff** brief with a checkable `Goal:` / `Done when:` block ([Task briefs](contracts.md)), checks it with `task kickoff:check`, and launches the worker through `task plot-session` with `--managed-by bot:<name>`.

[![Illustration of choosing the search task, opening a workspace and receiving a plan for approval.](../assets/launch-animation.gif)](../assets/launch-animation.gif)

The worker opens in its own Orca terminal and dedicated Git worktree. The launcher prints `plot-session: delivered` with the workspace path, session ID, and delivery evidence, then adds the `agent:claimed` label to the GitHub issue. [Issue ownership](issue-claims.md) covers claims, and the [launcher skill](../assets/skills/plot-session/SKILL.md) covers launch options and recovery.

> [!NOTE]
> A running process does not prove kickoff delivery. The launcher reports success only when it finds the exact kickoff inside the tool's own session record. If a launch fails, inspect the worker's terminal (a trust prompt is often waiting) before retrying.

Prefer to work without Orca bots? You can still open a standalone dispatcher terminal with `task dispatch -- claude slopmeister-dispatcher` (or `codex`), or run `task plot-session` directly.

## What the worker receives

Each task gets its own branch, its own Git worktree, and a fixed snapshot of its project rules. One worker can build the search box while another worker fixes a bug on a separate branch.

[![A checkout and selected plot produce a task worktree with its own branch, fixed instructions and one tool.](../assets/plot-session.svg)](../assets/plot-session.svg)

| Input | Claude Code | Codex | Antigravity (`agy`) |
|---|---|---|---|
| **Global rules** | `~/.claude/CLAUDE.md` | `~/.codex/AGENTS.md` | `~/.gemini/AGENTS.md` |
| **Plot agreement** | Fixed `CLAUDE.md` copy | Fixed `AGENTS.md` copy | Fixed `AGENTS.md` copy (Codex rendering, up to 24 KB) |
| **Skills** | Fixed `.claude/skills/` | Fixed `.agents/skills/` | Fixed `.agents/skills/` (Codex rendering) |
| **Permissions & trust** | Protected `.claude/settings.json` + access rules | `.codex/config.toml` + `.codex/rules/` | Inline `--settings` + `slopmeister-guard` hook (`target.unattended = true` plots only) |
| **Task** | Kickoff as the opening prompt | Kickoff as the opening prompt | Kickoff via `-i` as the opening prompt |

When a vault is configured, the agreement sends the worker to `fields/<plot>/CONTEXT.md` first ([Context and ownership](context-layer.md)). Delivered instructions stay fixed for the session's life, even if Slopmeister changes on `main`, unless you explicitly order a [rule reload](launcher-recovery.md#reload-rules). [The launcher](launcher.md) covers file grants, Git permissions, and delivery hygiene.

The worker tracks its decisions, current step, and evidence in an untracked `<TASK-ID>-NOTES.md` file at the root of its worktree.

## The ten steps (the spine)

Planned coding work follows one structured pipeline called **the spine**: one ticket, one worker, one task branch (shared across companion repos if the task spans multiple repositories). The worker runs the steps in order and stops only where your judgment is needed.

Every spine starts with a **tracer bullet**, the thinnest end-to-end slice that proves the feature works. For the shop, that means typing "blue" and seeing "Blue mug" before handling empty queries, no-match states, and edge cases. After local QA, a second tool checks the diff on a clean checkout and records what it observed.

[![The ten steps run from planning through independent review and testing to harvest on your order.](../assets/spine.svg)](../assets/spine.svg)

At the end of the spine, the worker also runs the live check named in its plan (or lists the exact command as owed when only a merge, install, or deploy can run it).

| # | Step | What the worker does | What you (or your bot) do |
|---|---|---|---|
| 1–2 | [sow](../assets/skills/sow/SKILL.md) | Defines the user outcome, checks existing tools and callers, scopes the smallest useful change, and sends one plan message listing any real forks or remote-consent needs. | Answer open choices. Routine approval is skipped when `slop spine explain` shows `plan_required: false` (the default). Otherwise answer once or let [Hypergrowth](../assets/skills/plot-session/hypergrowth.md) settle routine choices. Plan review and separate consent still apply. |
| 3 | [plan review](../assets/skills/cross-tool-review/SKILL.md) | Sends the plan to the default other tool (Codex for Claude and `agy` workers, Claude for Codex workers, or `agy` read-only on request), verifies every finding, prunes noise, and applies what survives. | |
| 4 | [implement](../assets/skills/implement/SKILL.md) | Builds the tracer bullet first, then the rest of the plan test-first inside `## Scope`. | |
| 5 | [local-qa](../assets/skills/local-qa/SKILL.md) & [execute-plan](../assets/skills/execute-plan/SKILL.md) | Drives the change like a real user, tries counterexamples to break it, runs local gates (`task check`), writes a [test guide](../assets/skills/test-guide/SKILL.md), and prepares the diff check. | |
| 6 | [diff review](../assets/skills/cross-tool-review/SKILL.md) | Has Claude Code or Codex review the diff and execute the test guide against a clean copy. (`agy` reviews read-only and never runs the step-6 guide.) | |
| 7 | [fix pass](../assets/skills/implement/SKILL.md) | Applies only the findings that survived `prune` and re-proves each fix. | |
| 8 | [hand off](../assets/skills/execute-plan/SKILL.md) | Ships the branch and PR via [deliver](../assets/skills/deliver/SKILL.md) where allowed, and reports the result with the test guide. | |
| 9 | Testing | Waits for acceptance. | Your manager bot checks the result and runs the Goal checks. You review the observed outcome (or run device-only checks) and accept. |
| 10 | [harvest](../assets/skills/harvest/SKILL.md) | Grooms docs/vault, merges if ordered, closes the issue, reports, and removes the worktree. | Order the end in any words, or type `/harvest` or `$harvest`. |

[![The search finds Blue mug, the other tool records a passing check, and the operator accepts testing.](../assets/proof-acceptance-animation.gif)](../assets/proof-acceptance-animation.gif)

On harvest the worker closes a finished GitHub issue or [hands it back](issue-claims.md) if the remaining work has no open pull request or unsaved changes. It runs its own cleanup.

If the search box finds the wrong product, send feedback to your bot or worker. When everything checks out, accept testing and order harvest.

[Independent testing](testing.md#the-diff-check-and-readable-handoff) explains how reviews and test guides run. The illustrations also have editable HTML sources at [launch-animation.html](../assets/launch-animation.html) and [proof-acceptance-animation.html](../assets/proof-acceptance-animation.html) (open at 640 x 400 with `#capture` and step `window.__seek(t)` every 100 ms to `window.__duration` to re-record).

## Pause and resume

Stopping at a question, hitting a gate, or reaching the context limit is a **pause**. The worktree, notes file, and issue claim stay intact, and the worker leaves a handoff with open questions and next commands.

After three context compactions, [automatic context redispatch](launcher-recovery.md) lets the worker's recovery owner replace it cleanly with a fresh conversation in the same worktree. This recovery is verified only on a Mac. On another host, your bot hands recovery to the Dispatcher, or tells you before the launch that recovery is unavailable. You or your bot can also trigger a manual replacement after the worker confirms its state is saved:

```bash
task plot-session -- <repo-root> slopmeister slopmeister-123-search-box --redispatch --tool claude < kickoff.md
```

Use `--tool codex` or `--tool agy` to match the worker's tool. The launcher verifies the workspace and configuration before closing the old worker and opening a fresh conversation with the same fixed rules. The replacement reads Git, `<TASK-ID>-NOTES.md`, and saved review evidence, then resumes at the first unfinished step without repeating completed reviews. After a crash, only what is saved on disk survives.

## What remains afterwards

| Kept | Removed on successful harvest |
|---|---|
| Pull request, issue, and closing comment | Task notes (only after proof and recovery records are saved) |
| Proof and recovery logs saved outside the worktree | Task worktree (the local Git branch stays) |
| Review verdicts under `<git-dir>/slopmeister-config/reviews/` | Other completed check runs for that workspace |
| Check runs still held by a live process or slot lease | |
| Claude transcript, Codex rollout, or `agy` conversation and receipt | |
| Kickoff files under `tmp/plot-session/` until a later launch clears them | |

## Follow-up work on a task branch

For an unchanged follow-up, verify the prior decision or permitted skip and the plan review before reuse. A changed plan follows sow again and gets a new review. After a pull request merges, [deliver](../assets/skills/deliver/SKILL.md) lets new commits descending from its head open a follow-up PR that names the latest merged predecessor, without repeating confirmed writes. Closed unmerged or ambiguous PRs are refused.
