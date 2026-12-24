# Swarm mode

Swarm mode is the default way every planet bot runs its crew. The bot plans, decides and orchestrates on its tool's default model, and each worker starts on the model tier that fits its work. A light model never orchestrates.

## Models, tiers and kinds

The built-in models and task kinds come from `assets/spine.toml`. Check the resolved profile for the host and planet. [Short-term overrides](#short-term-overrides) apply to launches, reviews and council runs.

- The default model does all ordinary work. Independent testers always run on it.
- Plan checks and diff tests use the support role shown by `ikarus spine explain`.
- The advanced model runs only on the operator's explicit order for that work, through `--model`. A bot or worker never chooses it.
- The light model is for very small, tightly scoped tasks and small freeform fixes.

The kinds `planning`, `hard`, `review` and `testing` start on the default tier, and `mechanical`, `routine` and `retrieval` on the light tier.

A bot adds `--kind <kind>` before the `--` separator and names no model. Use `--tier default|light '<reason>'` for a one-time change. Give one printable line of at most 200 characters. Neither option goes with `--model`, a native model or effort option, or OpenCode.

Before a launch, slot launch or redispatch, check the selected tool, model and tier. Stop on a mismatch. Do not rely on the launcher to correct a model name.

## Short-term overrides

For Claude, Codex and agy, the launcher reads `~/.config/ikarus/models.toml` on the target host, or `~/.config/slop/models.toml` when only that folder exists. If absent, it checks `~/.config/slopmeister/models.toml`. An invalid or unreadable file or an active pause stops launch and preflight. A pause also stops redispatch before the old worker is stopped. Check the selected model and effort after an override.

```toml
[default.claude]
model = "claude-sonnet-5-5"
effort = "high"
until = 2026-12-31T18:00:00+01:00

[pause.codex]
reason = "weekly limit reached"
until = 2026-12-31T18:00:00+01:00
```

Use `default`, `advanced`, `light` or `pause` followed by the tool name. Include the UTC offset. Entries expire at `until`. Review and council commands check this file when selecting models. A running session keeps its model.

## Limits

Every planet declares `light_tier = "on"`. In a planet without that line, and on agy, a light kind starts on the default tier with a notice, and `--tier light` is refused. A review, a test of a result, a proof session and a weekly session always start on the default tier. `ikarus review run` refuses every other model of that tool, and an effort below high.

The launcher cannot read a task. The bot keeps every task that touches a trust boundary or a production deploy on the default tier, and every unclear task, whatever kind it looks like. A task that reads or handles client data starts on the default tier unless the bot judges it routine. Never use `--model`, the operator-ordered route, to get around these limits.

The tiers change no hard limit, secret tier, native approval or merge route.

## A light worker

The bot says in the kickoff that the worker runs on the light tier and that this text applies. A light worker reports its result to its bot and never accepts or merges its own work, also under Autopilot. The bot verifies the result on its own default model and decides acceptance.

A redispatch keeps the worker's saved model when the tool can still use it. With another `--tool` it takes that tool's model of the same tier. `--redispatch --tier default '<reason>'` moves a stuck worker up, and nothing moves a worker down. The bot keeps [recovery](recovery.md) of every crew worker, whatever its model.

## Subagents inside a session

The launcher adds the order `Use ultracode` when `[orders]` of `spine.toml` has it for the model, by default none. That worker splits each step among subagents and workflows that think, read, write and check, also whole stages. It sets their number, effort and model, except the advanced one, and owns the result. Only rules marked "without the order" do not bind it. Approvals, proof, two reviews per stage and places and turns of heavy tests and builds stay. Any other kickoff line about helpers lifts only the limits it names.

Without the order a worker spawns no stage and by default gives each read-only sweep (searches, call sites, CI logs, file summaries) to the cheapest model, Haiku in Claude Code (`claude-haiku-5-5`), Luna in Codex (`gpt-6-luna`) and Hydrogen Low in agy (`gemini-4-hydrogen-low`). The call names it, `haiku` in the Agent tool and never a fork, `model` with `fork_turns` set to `none` in `spawn_agent`, or `TypeName` `research` with `Model` `Gemini Hydrogen (Low)` in `invoke_subagent`. Otherwise it gets the worker's model, a fork also its history. A sweep changes nothing.

No subagent gets a secret, and the worker checks each result. In a client planet a subagent may read that client's code and vault notes only if it surely has the worker's provider and account, otherwise no client data.

A default-tier worker may hand an edit to a helper, a subagent in its session. Without the order the edit is mechanical, on the light model, on no trust boundary, at most three at once, the worker names each helper's exact files, the change in each and its Done when entries, and the helper uses its file edit tool, never a shell command, only edits and reports, never plans and gets no client data. No helper works on a production deploy, commits, ships, merges or accepts its own work.

The worker reads each helper's full diff before keeping it and runs its checks itself. It reverts the rest, also outside the helper's list, and notes each edit as kept or reverted, with a reason.

## Helper workers

A default-tier worker may ask its bot for a helper worker, a session on the light tier in its own worktree, for a part that needs its own session. It mails its bot one status mail with the subject `Helper request`. The body names the kind, `mechanical`, `routine` or `retrieval`, the scope as exact files and the change in each, the acceptance check and the start commit, which the worker has committed on its own branch. The worker records the same request in its task notes. A worker has at most two helper workers at once, and they count against its bot's worker bound. A helper worker gets no client data and no secret, and works on no trust boundary and no production deploy.

The bot launches the helper as [Manage sessions](manage.md#helper-workers) describes. The helper runs freeform, and its commits ship only through the worker's pull request. Before its first commit, and never on a redispatch, it moves its new branch to the start commit with `git reset --keep <commit>`. If that refuses, it stops and mails the worker, and never forces it. It changes only its scope, commits locally, runs the acceptance check and mails the worker the commit hashes with the check's result. It never pushes, opens a pull request, merges or accepts its own work, and it plans and launches nothing.

The worker reads each commit's full diff with `git show <hash>` and runs the acceptance check itself. It takes each kept one with `git cherry-pick <hash>`, because worktrees of one checkout share their objects. The task notes record each commit as kept or dropped, with the reason, then the helper as done. Then the worker mails the bot. That mail finishes the helper. Its docking ships nothing. It reads back each kept commit as a `-` line of `git cherry <worker branch>` and ends with the finished removal, which keeps its local branch. The kept commits stay under the task's own proof.

## Measurement

After a confirmed launch with `--kind` or `--tier`, the launcher records the model, tier and branches in `tmp/plot-session/<name>.tier` under the Ikarus checkout. A nonempty `PLOT_SESSION_STATE_DIR` replaces that directory. Preflight writes no record. [Starlog](../starlog/sessions.md) can measure token use by model. Never assume a default tier.
