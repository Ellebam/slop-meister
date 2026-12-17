# Automatic worker recovery

The host meter is **off by default**. When enabled it checks local workers every two minutes. It can restart a worker at the compaction limit. Use `host:local` as recovery owner only after you enable it. Otherwise keep a verified bot or dispatcher as recovery owner. If none can act, report the gap.

## Check recovery with slop

Run `slop --json meter run --dry-run` to see which workers qualify without reserving or starting a session. The Rust command reads local transcripts directly. Check that the task, workspace and native session match. A worker needs at least three compactions, one live agent, an ended turn and an explicit empty wait. Proof workers and workers with another recovery owner stay out.

An `owner-held` result leaves the request available for a later run. Check the host drain and plot owner. For `unconfirmed-run`, check that the saved terminal and Run still match the live workspace.

For `question-not-clear`, check the [decision board](board.md), including outstanding answers. An unreadable board also blocks recovery. For `unknown-mode`, check the first five lines of the saved kickoff for `Mode: spine` or `Mode: freeform`.

`slop meter run` checks the worker and Run again, records the session under `~/.local/state/slop/` and calls the worker's pinned release with `launch --redispatch`. If the result is `launch-unconfirmed`, inspect the workspace and delivery record before any further action. A missing reply does not establish that the launch failed.

## Transfer plot ownership

Check `slop node status --host <old>`. A timeout allows no takeover. Use `slop node drain --host <old>` to hold dispatch and restart. From the successor bot's chat, run `slop node takeover --plot <plot> --from <old>`. Check the returned owner and confirmed hosts. Resolve incomplete worker records, claims or pending board questions before resuming. Approvals stay on the original Run and machine.

Only an explicit operator order can replace a drain with `--attested "<old> cannot act or restart for <plot>. Successor is <new>."` Use the actual host aliases and plot name. Keep the isolated writer stopped until it can return under a drain. Drain the temporary owner before running `slop node handback --plot <plot>` from the original bot. A returning primary that missed the transfer must be drained and see matching transfer records on the other hosts.

After handback, check `slop node status --host <alias>` on both hosts. A drain sets earlier returns to generation zero in `active`. A new handback restores them only when all hosts confirm the same return records. The original host resumes unrelated launches once every returned plot is active at its recorded generation. The temporary host checks the return against the original host before it lifts its drain. It stays drained while it owns another plot or awaits another return. Retrying an old handback cannot lift a later drain.

If the reply is lost or the command reports a committed handback with an unconfirmed drain, compare the plot, owner and generation on both hosts. If the original host is active for that generation and the other host still awaits confirmation, restore the route back to the original host and repeat the same handback. This confirms the return without transferring ownership again.

## Enable or update

Set up Context Meter for Claude and Codex. The agy client uses its own local store. Run `bin/slopmeister host-meter run --dry-run` from the checkout to see the action list without starting workers. Check the reported worker, owner and outstanding questions first.

Use the same named install to enable or update the job from this checkout. The job uses `~/.slopmeister/checkout`. If you move the checkout, [repair the link](home-install.md) from the new folder. A full install with `--all` never installs, updates, disables or restores these files. The doctor checks the job only when its files are present.

On Linux run

```sh
task home:install -- .config/systemd/user/slopmeister-host-meter.service .config/systemd/user/slopmeister-host-meter.timer
systemctl --user status slopmeister-host-meter.timer
```

On macOS run

```sh
task home:install -- Library/LaunchAgents/local.host-meter.plist
launchctl print "gui/$(id -u)/local.host-meter"
```

## How it works

1. The job acquires an exclusive non-blocking lock at `~/.local/state/slopmeister/host-meter.lock` (mode `0600`) so overlapping runs exit cleanly.
2. It reads local Orca worktrees once (`worktree ps --environment local --limit 10000 --agent-wait --json`), reads the host's local Context Meter once for Claude and Codex workers and reads agy's local store for agy workers.
3. For each local launcher-confirmed worker with no `proof_owner` whose owned non-symlink `<workspace folder>-NOTES.md` holds both `Context redispatch request: <session-id>` and `Context recovery owner: host:local` as whole lines in its first 8 KB (a leading list marker is allowed), the job confirms no open decision-board question for that worker's Run (failing closed when a board is configured and the `.run` file is missing or unreadable) and runs `context_redispatch.verify` with `owner=host:local` and `receiver=host:local`. Handoff and lab or deploy window readiness rely on [recovery.md](../src/skills/plot-session/recovery.md#worker-context-check), which requires the worker to verify both before writing its request marker. A request for the live session that fails a check of its notes, owner or saved state gives an action row `skipped` with its `reason`, such as `bad-owner-line`, on each run until it is corrected. A refusal by `verify`, such as `turn-not-ended`, is the `action` itself.
4. Immediately before launching, it re-reads `launch_identity` and local Orca status to reject stale or active sessions, records `<session-id>` atomically in `~/.local/state/slopmeister/host-meter-handled.json` (mode `0600`) so no session is redispatched twice, and invokes `<source_root>/bin/slopmeister plot-session ... --redispatch` locally on that host. If a redispatch fails (`redispatch-failed` or `repository-unreadable`), `host-meter` writes only the launcher's sanitized last error line (cut to 200 characters, without stdout or kickoff text) to stderr and the JSON action row, sends one Orca status message to the worker's saved manager bot when `state.json` names one, and exits nonzero. If the saved kickoff lacks a `Mode: spine` or `Mode: freeform` line in its first five lines (`unknown-mode`), `host-meter run` exits nonzero so systemd marks the service failed and `bin/slopmeister workstation doctor` surfaces it for manual recovery, and the manager repairs `unknown-mode` by restarting the worker with a kickoff that has the mode line.
5. Workers whose kickoff names a local bot or dispatcher session as sole recovery owner are skipped by `host-meter`, so two actors never race on the same worker. The manager's stall watch reads each host's own counts through `worker_status activity --meter` and only informs the manager of a worker that `host:local` owns.

## Uninstall and rollback

To stop automatic per-host timer runs without removing manual or bot-owned `context_redispatch.py verify` recovery, disable and remove the user service on that machine.

On Linux:

```sh
systemctl --user disable --now slopmeister-host-meter.timer
rm -f ~/.config/systemd/user/slopmeister-host-meter.timer ~/.config/systemd/user/slopmeister-host-meter.service
systemctl --user daemon-reload
```

On macOS:

```sh
launchctl bootout "gui/$(id -u)/local.host-meter"
rm -f ~/Library/LaunchAgents/local.host-meter.plist
```

Remove `~/.local/state/slopmeister/host-meter.lock` and `~/.local/state/slopmeister/host-meter-handled.json` only while no run is active. After rolling back the timer, name a local bot or dispatcher session as each worker's sole recovery owner in its kickoff so `context_redispatch.py verify` and `plot-session --redispatch` continue to run locally on that host.
