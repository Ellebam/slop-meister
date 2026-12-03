# Swarm mode

Swarm mode is the default way every plot bot runs its crew. The bot plans, decides and orchestrates on a strong model, and each worker starts on the model tier that fits its work. A weaker model never orchestrates.

## Tiers and kinds

`slopmeister/review/defaults.toml` names the models and efforts of both tiers and the default tier of each task kind. Planning, hard implementation, independent reviews and tests of results are the kinds `planning`, `hard`, `review` and `testing`, which start on the strong tier. Mechanical edits, routine changes and data retrieval are the kinds `mechanical`, `routine` and `retrieval`, which start on the cheap tier.

A bot adds `--kind <kind>` before the `--` separator and names no model. `--tier strong|cheap '<reason>'` overrides that default for this one launch. The reason is one printable line of at most 200 characters. The launch report prints the tier and the reason, and the launcher keeps both. Neither option goes with `--model`, a native model or effort option or OpenCode. A launch with neither option starts on the strong default.

## Limits

Every plot declares `cheap_tier = "on"`. In a plot without that line, a cheap kind starts on the strong tier with a notice, and `--tier cheap` is refused. A review, a test of a result, a proof session and a weekly session always start strong. `slopmeister review` refuses a reviewer below the strong tier.

The launcher cannot read a task. The bot keeps every task that touches a trust boundary or a production deploy on the strong tier, and every unclear task, whatever kind it looks like. A task that reads or handles client data starts on the strong tier unless the bot judges it routine. Never use `--model` to get around these limits. An explicit model stays the operator-ordered route.

The tiers change no hard limit, secret tier, native approval or merge route.

## A cheap worker

The bot says in the kickoff that the worker runs on the cheap tier and that this text applies. A cheap worker reports its result to its bot and never accepts or merges its own work, also under Night mode. The bot verifies the result on its own strong model and decides acceptance.

A redispatch keeps the worker's saved model. `--redispatch --tier strong '<reason>'` moves a stuck worker up, and nothing moves a worker down. The bot keeps [recovery](recovery.md) of every crew worker, whatever its model.

## Subagents inside a session

A worker may give read-only sweeps (search, list call sites, read CI logs, summarize files) to a subagent on the cheapest tier inside its own session, where its tool offers one: Haiku in Claude Code (`claude-haiku-5-5`, the `haiku` model option of its Agent tool) and Luna in Codex (`gpt-6-luna`). The `cheapest` entry of `slopmeister/review/defaults.toml` names the same two models. That subagent changes nothing and receives no client data and no secret. The worker checks what it returns before it relies on it. Edits stay on Sonnet or a stronger model. A sweep is not a stage of the spine.

A worker on the strong tier may also hand a mechanical edit to a helper, a subagent on the cheap tier inside its own session. For each helper it names the exact files, the change in each file and the helper's own Done when entries, which are the checks for its part of the goal. At most three helpers run at once. A helper receives no client data and no secret, and it works on no trust boundary and no production deploy. A helper makes its edits with its tool's file edit tool, never a shell command, so [glean](../glean/sessions.md#routes) can tell it from a sweep. It only edits and reports. It never plans, commits, pushes, opens a pull request, merges or accepts its own work.

The worker reads the full diff of each helper before it keeps it and runs the helper's Done when entries itself. It reverts every change it does not keep, also a change to a file outside the helper's list. The task notes record each helper edit as kept or reverted, with the reason. A helper is not a stage of the spine, and its edits stay under the task's own proof and diff check.

## Helper workers

A worker on the strong tier may ask its bot for a helper worker, a session on the cheap tier in its own worktree, for a part that needs its own session. It mails its bot one status mail with the subject `Helper request`. The body names the kind, `mechanical`, `routine` or `retrieval`, the scope as exact files and the change in each, the acceptance check and the start commit, which the worker has committed on its own branch. The worker records the same request in its task notes. A worker has at most two helper workers at once, and they count against its bot's worker bound. A helper worker receives no client data and no secret, and it works on no trust boundary and no production deploy.

The bot launches the helper as [Manage sessions](manage.md#helper-workers) describes. The helper runs freeform, and its commits ship only through the worker's pull request. Before its first commit, and never on a redispatch, it moves its new branch to the start commit with `git reset --keep <commit>`. If that refuses, it stops and mails the worker, and never forces it. It changes only its scope, commits locally, runs the acceptance check and mails the worker the commit hashes with the check's result. It never pushes, opens a pull request, merges or accepts its own work, and it plans and launches nothing.

The worker reads the full diff of each commit with `git show <hash>` and runs the acceptance check itself. It takes each commit it keeps with `git cherry-pick <hash>`, because worktrees of one checkout share their objects. The task notes record each commit as kept or dropped, with the reason. Then the worker records the helper as done in its task notes and mails the bot. That mail finishes the helper. Its harvest ships nothing. It reads back each kept commit as a `-` line of `git cherry <worker branch>` and ends with the finished removal, which keeps its local branch. The kept commits stay under the task's own proof and diff check.

## Measurement

Each launch with a kind or a tier keeps `tmp/plot-session/<name>.tier` in the Slopmeister checkout of its host, with the tier, the kind, the reason, the model and the delivery branches. [Glean](../glean/sessions.md#tiers) reports tokens and follow-up fixes per tier each week, and [per route](../glean/sessions.md#routes) the tokens, wall time and rework of each delivery. A helper worker's launch keeps its own record, so its tokens count under its own tier.
