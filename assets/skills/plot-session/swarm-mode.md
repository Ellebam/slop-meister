# Swarm mode

Swarm mode is the default way every plot bot runs its crew. The bot plans, decides and orchestrates on its tool's default model, and each worker starts on the model tier that fits its work. A light model never orchestrates.

## Models, tiers and kinds

`slopmeister/review/defaults.toml` is the one source of the models. A [short-term override](#short-term-overrides) can replace one for a while. Each tool has a default, an advanced and a light model, and the file names the default tier of each task kind.

- The default model does all ordinary work. Independent testers always run on it.
- `slopmeister review` runs on the `reviewer` entry of the reviewing tool in that file, or on its default model without one.
- The advanced model runs only on the operator's explicit order for that work, through `--model`. A bot or worker never chooses it.
- The light model is for very small, tightly scoped tasks and small freeform fixes.

The kinds `planning`, `hard`, `review` and `testing` start on the default tier, and `mechanical`, `routine` and `retrieval` on the light tier.

A bot adds `--kind <kind>` before the `--` separator and names no model. `--tier default|light '<reason>'` overrides that default for this one launch. The reason is one printable line of at most 200 characters. The launch report prints the tier and reason. Neither option goes with `--model`, a native model or effort option, or OpenCode. A launch with neither option starts on the default model, also an agy launch without `--model`.

Every launch, slot launch and redispatch checks its model. When the model belongs to another tool, or an override replaces it, the launch starts on the tool's own model of the same tier and prints `plot-session: model changed from "<asked>" to "<used>"` with the reason. An alias such as `opus`, or a name that the file does not know, starts unchanged. OpenCode models are not checked.

## Short-term overrides

`~/.config/slopmeister/models.toml` on the host that runs the worker replaces a model or pauses a tool until a set time, with no commit. Each entry needs every key shown here.

```toml
[default.claude]
model = "claude-sonnet-5-5"
effort = "high"
until = 2026-12-31T18:00:00+01:00

[pause.codex]
reason = "weekly limit reached"
until = 2026-12-31T18:00:00+01:00
```

The first part of a table name is `default`, `advanced`, `light` or `pause`, the second is the tool. The end time needs its offset from UTC. After it the entry has no effect, so it can stay in the file. A launch on a paused tool is refused with the reason and the end time, before anything is created. A file with an error refuses every launch except OpenCode and names the wrong entry. An override does not change reviews, council mode, subagents or the weekly measurement, and it does not touch a running session. A worker that started on the model of an override keeps it on a later redispatch, until `--redispatch --tier default '<reason>'` moves it back.

## Limits

Every plot declares `light_tier = "on"`. In a plot without that line, and on agy, a light kind starts on the default tier with a notice, and `--tier light` is refused. A review, a test of a result, a proof session and a weekly session always start on the default tier. `slopmeister review` refuses every other model of that tool, and an effort below high.

The launcher cannot read a task. The bot keeps every task that touches a trust boundary or a production deploy on the default tier, and every unclear task, whatever kind it looks like. A task that reads or handles client data starts on the default tier unless the bot judges it routine. Never use `--model`, the operator-ordered route, to get around these limits.

The tiers change no hard limit, secret tier, native approval or merge route.

## A light worker

The bot says in the kickoff that the worker runs on the light tier and that this text applies. A light worker reports its result to its bot and never accepts or merges its own work, also under Hypergrowth. The bot verifies the result on its own default model and decides acceptance.

A redispatch keeps the worker's saved model when the tool can still use it. With another `--tool` it takes that tool's model of the same tier. `--redispatch --tier default '<reason>'` moves a stuck worker up, and nothing moves a worker down. The bot keeps [recovery](recovery.md) of every crew worker, whatever its model.

## Subagents inside a session

By default a worker gives each read-only sweep (searches, call sites, CI logs, file summaries) to a subagent on the cheapest model, Haiku in Claude Code (`claude-haiku-5-5`), Luna in Codex (`gpt-6-luna`) and Flash-Lite in agy (`gemini-3.5-flash-lite`). The call names it, `haiku` in the Agent tool and never a fork, `model` with `fork_turns` set to `none` in `spawn_agent`, or `TypeName` `research` with `Model` `flash_lite` in `invoke_subagent`. Otherwise it gets the worker's model, and a fork its history. It changes nothing, gets no secret, is no spine stage, and the worker checks its result. Its model has the worker's provider and account, so in a client plot it may read that client's code and vault notes. Without that certainty, or on another provider's model, it gets no client data.

A worker on the default tier may also hand a mechanical edit to a helper, a subagent on the light model inside its own session. For each helper it names the exact files, the change in each file and the helper's own Done when entries, which are the checks for its part of the goal. At most three helpers run at once. A helper receives no client data and no secret, and it works on no trust boundary and no production deploy. A helper makes its edits with its tool's file edit tool, never a shell command, so [glean](../glean/sessions.md#routes) can tell it from a sweep. It only edits and reports. It never plans, commits, pushes, opens a pull request, merges or accepts its own work.

The worker reads the full diff of each helper before it keeps it and runs the helper's Done when entries itself. It reverts every change it does not keep, also a change to a file outside the helper's list. The task notes record each helper edit as kept or reverted, with the reason. A helper is not a stage of the spine, and its edits stay under the task's own proof and diff check.

## Helper workers

A worker on the default tier may ask its bot for a helper worker, a session on the light tier in its own worktree, for a part that needs its own session. It mails its bot one status mail with the subject `Helper request`. The body names the kind, `mechanical`, `routine` or `retrieval`, the scope as exact files and the change in each, the acceptance check and the start commit, which the worker has committed on its own branch. The worker records the same request in its task notes. A worker has at most two helper workers at once, and they count against its bot's worker bound. A helper worker receives no client data and no secret, and it works on no trust boundary and no production deploy.

The bot launches the helper as [Manage sessions](manage.md#helper-workers) describes. The helper runs freeform, and its commits ship only through the worker's pull request. Before its first commit, and never on a redispatch, it moves its new branch to the start commit with `git reset --keep <commit>`. If that refuses, it stops and mails the worker, and never forces it. It changes only its scope, commits locally, runs the acceptance check and mails the worker the commit hashes with the check's result. It never pushes, opens a pull request, merges or accepts its own work, and it plans and launches nothing.

The worker reads the full diff of each commit with `git show <hash>` and runs the acceptance check itself. It takes each commit it keeps with `git cherry-pick <hash>`, because worktrees of one checkout share their objects. The task notes record each commit as kept or dropped, with the reason. Then the worker records the helper as done in its task notes and mails the bot. That mail finishes the helper. Its harvest ships nothing. It reads back each kept commit as a `-` line of `git cherry <worker branch>` and ends with the finished removal, which keeps its local branch. The kept commits stay under the task's own proof and diff check.

## Measurement

Each launch with a kind, a tier or the model of an override keeps `tmp/plot-session/<name>.tier` in the Slopmeister checkout of its host, with the tier, the kind, the reason, the model and the delivery branches. [Glean](../glean/sessions.md#tiers) measures each tier and [route](../glean/sessions.md#routes) weekly. A helper worker's launch keeps its own record, so its tokens count under its own tier.
