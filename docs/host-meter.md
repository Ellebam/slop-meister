# Automatic worker recovery

With the host meter a worker can keep going on its own after a very long chat. It checks the workers on its computer every two minutes. At the compaction limit it restarts a worker in a new conversation that continues from the worker's notes. It is off by default, and you can [turn it on](#enable-or-update).

Use `host:local` as recovery owner only after you enable it. Otherwise keep a verified bot or dispatcher as recovery owner. If none can act, report the gap.

## Check recovery with ikarus

Run `ikarus --json meter run --dry-run` to see which workers qualify without reserving or starting a session. The `checked` field counts workspaces with agents. A workspace can pass through this list without a count if it has no current recovery request. Check the task, workspace and native session in the action list. A worker needs at least three compactions, one live agent, an ended turn and an explicit empty wait. Proof workers and workers with another recovery owner stay out.

An `owner-held` result leaves the request available for a later run. Check the host drain and planet owner. For `unconfirmed-run`, check that the saved terminal and Run still match the live workspace.

For `question-not-clear`, check the [decision board](board.md), including outstanding answers. `board-unreadable` means that the board could not be read, which also blocks recovery. For `unknown-mode`, check that the saved kickoff is readable. If it has a `Mode:` line, one of its first five lines must be exactly `Mode: spine` or `Mode: freeform`.

If other users can read the agy folder and database, the meter checks the workspace in a private temporary copy of the database and its write-ahead log. This keeps SQLite from creating files in the agy folder. An unsafe path, a rollback journal or a change during the copy gives `unavailable-meter`. If a write interrupted the copy, retry after it finishes. If the database and log together exceed 64 MiB, the meter stays unavailable until their combined size falls within that limit. The reader removes its copy on return. A forced stop can leave a private copy in the temporary folder.

`ikarus meter run` checks the worker and Run again, records the session under `~/.local/state/slop/` and calls the worker's pinned release with `launch --redispatch`. If the result is `launch-unconfirmed`, inspect the workspace and delivery record before any further action. A missing reply does not establish that the launch failed.

### Background work is still open

`background-open` means that the turn has ended, but the client still waits for something. The `kind` field names it as `command`, `helper agent`, `timer` or `watch`, or several of them. It is read from the Claude session log and is only a label. It never allows a restart. `unknown` means that the log shows no match or that the worker runs another client. A turn that still runs gives `turn-not-ended`.

The job stops nothing. After 30 minutes in this state it sends the worker's manager one mail with the kind. The restart follows by itself once the work ends.

### A check refuses the restart

Some results are normal waits and give no mail. These are `turn-not-ended`, `wait-not-clear`, `question-not-clear`, `open-question-or-window`, `other-owner`, `owner-held` and `already-handled`. Every other refusal, for example `unconfirmed-run`, `bad-owner-line` or `below-threshold`, keeps the worker without its restart until someone corrects the cause. After 30 minutes the worker's manager gets one mail for each reason. A normal wait before that mail starts the 30 minutes again. After the mail the same reason stays silent for the rest of the session.

The mail names itself as an automatic notice and uses the saved terminal of the worker as its sender. If that terminal is missing or belongs to another workspace, the row shows `"mail":"not-sent"` with the cause in `mailError`, and the next run tries again.

### The Claude sign-in has ended

`ikarus worker status` shows `claude-login` as the `wait` of a worker whose last answer is the client's own sign-in error. The armed worker watch wakes the manager once for each host. It wakes again only after a worker of that host got an answer in between.

### A restart fails

`launch-failed` means that the launcher refused or stopped. The `reason` field holds its first cause, masked and cut to 200 characters. The manager gets one mail with that reason and the command that starts the worker by hand. The job tries once more in a later run and never again after that.

- If the old session still runs, it stays untouched. The second try needs all normal checks again.
- If the old session is gone, the second try starts only when no client process and no live terminal is in the workspace. A terminal whose closing is not confirmed counts as live. Otherwise the row shows `skipped` with the reason `workspace-not-empty` and nothing starts.
- While the planet owner is held, the second try waits for a later run.
- If someone started a new session or removed the workspace, the job drops the case.

`launch-unconfirmed` also gives one mail but no second try, because the new session can still arrive. A mail that could not leave is sent at the second failure. If no manager is saved for the worker, both kinds of mail go to the dispatcher bot. The exit code of the job stays zero in these cases.

## Transfer planet ownership

Check `ikarus node status --host <old>`. A timeout allows no takeover. Use `ikarus node drain --host <old>` to hold dispatch and restart. From the successor bot's chat, run `ikarus node takeover --plot <plot> --from <old>`. Check the returned owner and confirmed hosts. Resolve incomplete worker records, claims or pending board questions before resuming. Approvals stay on the original Run and machine.

Only an explicit operator order can replace a drain with `--attested "<old> cannot act or restart for <plot>. Successor is <new>."` Use the actual host aliases and planet name. Keep the isolated writer stopped until it can return under a drain. Drain the temporary owner before running `ikarus node handback --plot <plot>` from the original bot. A returning primary that missed the transfer must be drained and see matching transfer records on the other hosts.

After handback, check `ikarus node status --host <alias>` on both hosts. A drain sets earlier returns to generation zero in `active`. A new handback restores them only when all hosts confirm the same return records. The original host resumes unrelated launches once every returned planet is active at its recorded generation. The temporary host checks the return against the original host before it lifts its drain. It stays drained while it owns another planet or awaits another return. Retrying an old handback cannot lift a later drain.

If the reply is lost or the command reports a committed handback with an unconfirmed drain, compare the planet, owner and generation on both hosts. If the original host is active for that generation and the other host still awaits confirmation, restore the route back to the original host and repeat the same handback. This confirms the return without transferring ownership again.

## Enable or update

To turn the restart on, set `core = true` under `[features]` in `~/.config/ikarus/config.toml` and list this computer under `agent_hosts` in the [hosts file](agent-hosts.md#the-hosts-file). Then run `ikarus node units`. On the computer under `bots` it also adds the [weekly jobs](home-install.md#optional-weekly-sessions).

Run `ikarus redispatch inspect --workspace "$PWD"` inside the worker to check its count. Compare it with `ikarus worker status --environment local` on the same host. Check the reported worker, owner and outstanding questions before enabling the job.

Check `ikarus node units --check` for the managed `slop-meter` job. On macOS, check the [job log destinations](home-install.md#macos-job-logs) before setup or updates. Review the selected services and host before installing or updating units with `ikarus node units`. Check the service log for failed runs.

## How it works

1. The job acquires an exclusive non-blocking lock at `~/.local/state/slop/host-meter.lock` (mode `0600`) so overlapping runs exit cleanly.
2. It lists local Orca worktrees. For eligible requests it uses the same reader as `redispatch inspect`, `redispatch verify` and `worker status`. On the worker’s host, the reader selects the confirmed Claude or Codex session from local transcripts or checks the agy conversation in its local store. A Claude lookup asks each of up to 20,000 project folders for the log of the session, so other logs and tool output do not count. A Codex lookup checks up to 20,000 entries per root. The 5,000-file limit on a full usage scan still applies. An incomplete search, ambiguous match or unknown figures block recovery.
3. For each local launcher-confirmed worker with no `proof_owner` whose owned non-symlink `<workspace folder>-NOTES.md` holds both `Context redispatch request: <session-id>` and `Context recovery owner: host:local` as whole lines in its first 1 MiB (a leading list marker is allowed), the job confirms no open decision-board question for that worker's Run (failing closed when a board is configured and the `.run` file is missing or unreadable) and runs `context_redispatch.verify` with `owner=host:local` and `receiver=host:local`. Handoff and lab or deploy window readiness rely on [recovery.md](../assets/skills/launch-agent/recovery.md#worker-context-check), which requires the worker to verify both before writing its request marker. A `Restart blocked: <what>` line in the notes holds the restart back as `open-question-or-window`. A request for the live session that fails a check of its notes, owner or saved state gives an action row `skipped` with its `reason`, such as `bad-owner-line`, on each run until it is corrected. A refusal by `verify`, such as `turn-not-ended`, is the `action` itself.
4. Immediately before launching, it reads the launch identity and the local Orca status again and rejects a stale or changed session. It records the session in `~/.local/state/slop/host-meter-handled.json` (mode `0600`) and calls the worker's pinned release with `launch ... --redispatch` on that host. A recorded session is not started again, except for the one more try below. When the saved kickoff has no `Mode:` line, the restart text says so and the worker’s rules for a kickoff without the line decide, as at the start. Another value after `Mode:`, another spelling or a line further down gives `unknown-mode`. Restart that worker by hand with a kickoff that has the right line.
5. The host meter skips workers assigned to a bot or dispatcher. The manager’s stall watch reads each host’s own counts and only informs the manager of a worker that `host:local` owns.

## Cost record

`~/.local/state/slop/cost.jsonl` keeps what a task cost after its workspace is gone. Each host has its own file (mode `0600`) with one JSON object on each line. Times are Unix seconds. A field is `null` when its value is unknown, never `0`.

| `kind` | Written by | Fields |
|---|---|---|
| `review` | `ikarus review run`, for each reviewer that started | `task`, `repository`, `mode`, `tool`, `model`, `start`, `end`, `verdict` or `failure`, `tokens` |
| `gate` | `ikarus spine gate`, also at its time limit (`exit_code` 124). `start` comes after the wait for a place | `task`, `repository`, `depth`, `start`, `end`, `exit_code` |
| `limit` | `ikarus meter run`, one line for each limit and limit week | `tool`, `limit`, `plan`, `percent`, `reset`, `at` |

`tokens` holds `input` (new input), `cache_write`, `cache_read`, `output` and `total`, each only as the tool names it. Codex names one total. The total of agy is `input` plus `output`, without `cache_read`.

The meter reads `orca account list` after its other work and copies no account data. A newer reading replaces the line of the same limit week. Two reset times less than one hour apart are the same week. While the meter is off, the percent stays unknown.

If a line cannot be written, the command keeps its result and says so on standard error. A killed `ikarus` command, a council run and a limit without a reset time leave no line. Accounts of the same tool are told apart only by their reset time.

## Uninstall and rollback

The commands below stop the restart timer `slop-meter` on this computer and remove its files. You or a bot can still recover a worker by hand. `ikarus redispatch verify` tells you whether a worker needs recovery. Launching with `--redispatch` restarts the worker.

On Linux:

```sh
systemctl --user disable --now slop-meter.timer
rm -f ~/.config/systemd/user/slop-meter.timer ~/.config/systemd/user/slop-meter.service
systemctl --user daemon-reload
```

On macOS:

```sh
launchctl bootout "gui/$(id -u)/slop-meter"
rm -f ~/Library/LaunchAgents/slop-meter.plist
```

An older installation can have the same schedule under `slopmeister-host-meter` on Linux or `local.host-meter` on macOS. In that case, `ikarus node units` stops with `duplicate or conflicting schedule` or `duplicate loaded schedule`. Run the same steps with the old name to remove it.

`ikarus node units` installs the `slop-meter` timer again as long as `core = true` stays set and `agent_hosts` lists this computer. You may remove `~/.local/state/slop/host-meter.lock` and `~/.local/state/slop/host-meter-handled.json` only while no run is active. After you remove the timer, each worker's kickoff must name a local bot or dispatcher session as its only recovery owner. That owner then checks and restarts workers on that computer.
